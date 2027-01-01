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

        # `cram build` packs this directory tree: the static pot, plus the
        # tools pot executes (git-twig is linked into pot as a crate). A host
        # needs git; the artifact carries the rest. One `bin` directory keeps
        # every binary on the PATH cram builds for the app.
        cramEnv = pkgs.buildEnv {
          name = "pot-${version}-cram";
          pathsToLink = [ "/bin" ];
          paths = [
            potStatic
            pkgs.devenv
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
