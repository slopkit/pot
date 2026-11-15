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
      in
      {
        packages.default = pot;
        packages.pot = pot;
        # `cram.toml` packs this output: one self-contained Linux binary.
        packages.static = potStatic;
        packages.cram = potStatic;

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
            worktrunk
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
