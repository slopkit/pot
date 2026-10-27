{
  pkgs,
  ...
}:
{
  languages.rust = {
    enable = true;
    # toolchain comes from rust-toolchain.toml
  };

  packages = with pkgs; [
    curl
    git
    jq
    worktrunk
  ];

  enterShell = ''
    echo "pot: $(cargo --version)"
    echo "wt:  $(wt --version 2>/dev/null || echo 'not installed')"
  '';

  scripts.test.exec = "cargo test --locked";
  scripts.e2e.exec = "bash tests/e2e.sh";
}
