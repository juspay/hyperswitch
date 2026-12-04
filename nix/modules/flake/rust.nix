{ inputs, ... }:
{
  imports = [
    inputs.rust-flake.flakeModules.default
    inputs.rust-flake.flakeModules.nixpkgs
  ];
  perSystem = { pkgs, system, ... }: {
    # Build pkgs with the plain nixpkgs entrypoint; rust-flake's NixOS-module
    # `nixpkgs.hostPlatform` path fails to evaluate against current nixpkgs.
    nixpkgs.pkgs = import inputs.nixpkgs {
      inherit system;
      # cypress (qa shell) is unfree and flagged insecure in current nixpkgs
      config =
        let isCypress = p: (p.pname or "") == "cypress";
        in {
          allowUnfreePredicate = isCypress;
          allowInsecurePredicate = isCypress;
        };
    };
    rust-project.toolchain = pkgs.rust-bin.fromRustupToolchain {
      channel = "1.88.0";
    };
  };
}
