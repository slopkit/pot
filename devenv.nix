{
  pkgs,
  ...
}:
{
  languages.rust = {
    enable = true;
    # nixpkgs provides Rust here; rust-toolchain.toml pins rustup outside Nix.
  };

  packages = with pkgs; [
    curl
    git
    jq
    worktrunk
  ];

  enterShell = ''
    echo "pot dev shell"
    echo "  cargo:  $(cargo --version)"
    echo "  wt:     $(wt --version 2>/dev/null || echo 'not installed')"
    echo "  devenv: $(devenv --version 2>/dev/null || echo 'not installed')"
    echo "  next:   cargo test, then bash tests/e2e.sh"
  '';

  scripts.test.exec = "cargo test --locked";
  scripts.e2e.exec = "bash tests/e2e.sh";
}
