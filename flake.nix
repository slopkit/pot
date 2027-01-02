{
  description = "pot — stack orchestrator for SlopKit stacks";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay/a1f0647af3cee99ebb5588c72b326ec46437bd9f";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      flake-utils,
      crane,
      rust-overlay,
      ...
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
        # The Rust of rust-toolchain.toml, not that of nixpkgs, with the standard
        # library for the system that `p` builds for.
        rustFor =
          p:
          ((rust-overlay.lib.mkRustBin { } p).fromRustupToolchainFile ./rust-toolchain.toml).override {
            targets = [ p.stdenv.targetPlatform.rust.rustcTarget ];
          };
        craneLib = (crane.mkLib pkgs).overrideToolchain rustFor;
        # nixpkgs strips debug information only (`strip -S`) and crane adds
        # nothing, so the symbol table stayed in the program: 2,107,728 of
        # the static pot's 9,347,544 bytes. Nothing reads it: a panic names
        # file and line from the program's own data.
        stripAll = {
          stripAllList = [ "bin" ];
        };
        src = craneLib.cleanCargoSource ./.;
        commonArgs = {
          inherit src;
          strictDeps = true;
        }
        // stripAll;
        cargoArtifacts = craneLib.buildDepsOnly commonArgs;
        pot = craneLib.buildPackage (
          commonArgs
          // {
            inherit cargoArtifacts;
            doCheck = false;
            meta.mainProgram = "pot";
          }
        );

        # The cram artifact runs a private store through bwrap/proot. A static
        # musl binary keeps that closure independent of the host glibc and
        # libgcc, so a host store changing underneath the artifact cannot break
        # the app with `libgcc_s.so.1: cannot open shared object file`.
        staticPkgs = nixpkgs.legacyPackages.${system}.pkgsStatic;
        craneLibStatic = (crane.mkLib staticPkgs).overrideToolchain rustFor;
        staticArgs = {
          src = craneLibStatic.cleanCargoSource ./.;
          strictDeps = true;
        }
        // stripAll;
        potStatic = craneLibStatic.buildPackage (
          staticArgs
          // {
            cargoArtifacts = craneLibStatic.buildDepsOnly staticArgs;
            doCheck = false;
            meta.mainProgram = "pot";
          }
        );

        # The devenv that ships with pot: nixpkgs' devenv, the same build, with
        # only what `pot up`, `pot down`, `pot clean` and `pot ci` reach. Left
        # out:
        #   - devenv-run-tests, the harness for devenv's own tests, and the
        #     secretspec command line (devenv links secretspec as a crate):
        #     devenv starts neither;
        #   - cachix, which only `cachix.push` runs: devenv takes it from PATH,
        #     or builds the profile's `cachix.package`;
        #   - nixd, which only `devenv lsp` runs: devenv takes it from PATH.
        # devenv-proxy stays: `process.proxy.enable` needs it beside devenv.
        # Both programs lose their symbol tables, which nixpkgs keeps. The
        # download went from 117 to 73 MB and from 92 to 73 store paths.
        devenvForPot =
          pkgs.runCommand "devenv-${pkgs.devenv.version}"
            {
              nativeBuildInputs = [
                pkgs.binutils
                pkgs.makeBinaryWrapper
              ];
              meta = {
                inherit (pkgs.devenv.meta) description homepage license;
                mainProgram = "devenv";
              };
            }
            ''
              # A program that a later devenv adds is a decision, not a default.
              for program in ${pkgs.devenv}/* ${pkgs.devenv}/bin/* ${pkgs.devenv}/bin/.*-wrapped; do
                case ''${program##*/} in
                  bin | share) ;;
                  devenv | .devenv-wrapped | devenv-proxy) ;;
                  devenv-run-tests | .devenv-run-tests-wrapped | secretspec) ;;
                  *)
                    echo "devenvForPot: nixpkgs' devenv has a new program, ''${program##*/}: ship it or leave it out" >&2
                    exit 1
                    ;;
                esac
              done
              mkdir -p $out/bin
              for program in .devenv-wrapped devenv-proxy; do
                install -m 755 ${pkgs.devenv}/bin/$program $out/bin/$program
                strip --strip-all $out/bin/$program
              done
              # As nixpkgs wraps it, without cachix and nixd on PATH.
              makeBinaryWrapper $out/bin/.devenv-wrapped $out/bin/devenv \
                --inherit-argv0 \
                --prefix PATH : $out/bin ${
                  pkgs.lib.optionalString (
                    pkgs.glibcLocalesUtf8 != null
                  ) "--set-default LOCALE_ARCHIVE ${pkgs.glibcLocalesUtf8}/lib/locale/locale-archive"
                }
              # nixpkgs also adds helpers through its wrapper: cachix and nixd
              # came that way. makeBinaryWrapper keeps its arguments as text in
              # the program, so stop when nixpkgs' differ in anything else.
              arguments() {
                strings "$1/bin/devenv" | sed -n '/^makeCWrapper /,/[^\]$/p' | sed "s|$1|devenv|g"
              }
              ours=$(arguments $out)
              theirs=$(arguments ${pkgs.devenv} | sed -E 's#:/nix/store/[a-z0-9]{32}-(cachix|nixd)-[^:/]*/bin##g')
              if [ -z "$ours" ] || [ "$ours" != "$theirs" ]; then
                echo "devenvForPot: nixpkgs wraps devenv in another way now: ship what it adds or leave it out" >&2
                printf 'nixpkgs, without cachix and nixd:\n%s\nhere:\n%s\n' "$theirs" "$ours" >&2
                exit 1
              fi
            '';

        # `cram build` packs this directory tree: the static pot, plus the
        # tools pot executes (git-twig is linked into pot as a crate). A host
        # needs git; the artifact carries the rest. One `bin` directory keeps
        # every binary on the PATH cram builds for the app.
        cramEnv = pkgs.buildEnv {
          name = "pot-${version}-cram";
          pathsToLink = [ "/bin" ];
          paths = [
            potStatic
            devenvForPot
          ];
          meta = {
            description = "pot and devenv in one self-extracting binary";
            mainProgram = "pot";
          };
        };
      in
      {
        packages.default = pot;
        packages.pot = pot;
        # `cram.toml` packs this output: one self-contained Linux binary.
        packages.static = potStatic;
        packages.cram = cramEnv;

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            (rustFor pkgs)
            curl
            jq
            git
          ];
        };

        formatter = pkgs.nixfmt;

        checks.default = pot;
        checks.static = potStatic;
      }
    );
}
