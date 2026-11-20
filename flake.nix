{
  description = "pot — stack orchestrator for SlopKit stacks";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      crane,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
        craneLib = crane.mkLib pkgs;
        src = craneLib.cleanCargoSource ./.;
        commonArgs = {
          inherit src;
          strictDeps = true;
          nativeBuildInputs = [ pkgs.pkg-config ];
        };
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
        craneLibStatic = crane.mkLib staticPkgs;
        staticArgs = {
          src = craneLibStatic.cleanCargoSource ./.;
          strictDeps = true;
        };
        potStatic = craneLibStatic.buildPackage (
          staticArgs
          // {
            cargoArtifacts = craneLibStatic.buildDepsOnly staticArgs;
            doCheck = false;
            meta.mainProgram = "pot";
          }
        );

        # git-twig is not in nixpkgs at this revision. It is a small workspace
        # with one binary, built from the tagged source so the artifact can
        # carry the optional worktree backend.
        git-twig = pkgs.rustPlatform.buildRustPackage {
          pname = "git-twig";
          version = "0.5.0";
          src = pkgs.fetchFromGitHub {
            owner = "leostera";
            repo = "git-twig";
            rev = "v0.5.0";
            hash = "sha256-vEa6tAzI0yomBed344nhcczYMM0NM3dhaWmpc3tKDEk=";
          };
          cargoHash = "sha256-PBi8+tOwNV7w2L8grYAmEk8sg497pzd8MH3c6WmmSZo=";
          cargoBuildFlags = [
            "-p"
            "git-twig"
          ];
          nativeCheckInputs = [ pkgs.git ];
          # The Nix sandbox denies the setgid/setuid syscalls this test makes.
          checkFlags = [
            "--skip"
            "destination_setgid_directories_match_git"
          ];
          installPhase = ''
            runHook preInstall
            install -Dm755 target/*/release/git-twig $out/bin/git-twig
            runHook postInstall
          '';
          meta = {
            description = "Git worktrees using native copy-on-write files";
            homepage = "https://github.com/leostera/git-twig";
            license = pkgs.lib.licenses.mit;
            mainProgram = "git-twig";
          };
        };

        # `cram build` packs this directory tree: the static pot, plus the three
        # tools pot executes. A host needs git; the artifact carries the rest.
        # One `bin` directory keeps every binary on the PATH cram builds for the
        # app.
        cramEnv = pkgs.buildEnv {
          name = "pot-${version}-cram";
          pathsToLink = [ "/bin" ];
          paths = [
            potStatic
            pkgs.devenv
            pkgs.worktrunk
            git-twig
          ];
          meta = {
            description = "pot, devenv, worktrunk, and git-twig in one self-extracting binary";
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
            cargo
            rustc
            rustfmt
            clippy
            worktrunk
            git-twig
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
