{
  pkgs,
  inputs,
  ...
}:
{
  # `cram dev` for this checkout: rebuilds and releases pot locally whenever
  # tracked files change and puts the latest build on PATH as `pot`.
  imports = [ "${inputs.cram}/nix/devenv-module.nix" ];

  languages.rust = {
    enable = true;
    # nixpkgs provides Rust here; rust-toolchain.toml pins rustup outside Nix.
  };

  packages = with pkgs; [
    curl
    git
    jq
  ];

  enterShell = ''
    echo "pot dev shell"
    echo "  cargo:  $(cargo --version)"
    echo "  git:    $(git --version)"
    echo "  devenv: $(devenv --version 2>/dev/null || echo 'not installed')"
    echo "  next:   cargo test, then bash tests/e2e.sh"
  '';

  scripts.test.exec = "DO_NOT_TRACK=1 cargo test --locked";
  scripts.e2e.exec = "DO_NOT_TRACK=1 bash tests/e2e.sh";
}
