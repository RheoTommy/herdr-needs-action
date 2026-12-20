{
  description = "herdr plugin and herdr-core watcher that mark agent panes as needing action until you handle them";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Where the checks and the dev shell take herdr and herdr-core from: any
    # flake with them in packages or legacyPackages, nixpkgs included, so that a
    # user can make it follow the flake they install from and check against
    # those builds. llm-agents by default rather than nixpkgs, since it
    # packages each release within a day. The packages themselves do not depend
    # on herdr or herdr-core: they call the binary that runs them.
    herdr-pkgs.url = "github:numtide/llm-agents.nix";
  };

  outputs =
    {
      self,
      nixpkgs,
      herdr-pkgs,
    }:
    let
      herdrFor = system: (herdr-pkgs.packages or herdr-pkgs.legacyPackages).${system}.herdr;
      herdrCoreFor = system: (herdr-pkgs.packages or herdr-pkgs.legacyPackages).${system}.herdr-core;
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (
          system: f system nixpkgs.legacyPackages.${system}
        );
    in
    {
      packages = forAllSystems (
        _: pkgs: {
          default = pkgs.callPackage ./nix/package.nix { };
          hc-needs-action = pkgs.callPackage ./nix/hc-package.nix { };
          herdr-app-mod = pkgs.callPackage ./nix/herdr-app-mod.nix { };
        }
      );

      checks = forAllSystems (
        system: pkgs: {
          package = self.packages.${system}.default;
          hc-package = self.packages.${system}.hc-needs-action;
          herdr-app-mod = self.packages.${system}.herdr-app-mod;
          integration = pkgs.callPackage ./nix/integration.nix {
            herdr = herdrFor system;
            plugin = self.packages.${system}.default;
          };
          hc-integration = pkgs.callPackage ./nix/hc-integration.nix {
            herdr-core = herdrCoreFor system;
            watcher = self.packages.${system}.hc-needs-action;
          };
        }
      );

      devShells = forAllSystems (
        system: pkgs: {
          default = pkgs.mkShell {
            packages = [
              pkgs.cargo
              pkgs.rustc
              pkgs.clippy
              pkgs.rustfmt
              pkgs.rust-analyzer
              pkgs.jq
              (herdrFor system)
              (herdrCoreFor system)
            ];
            env.RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
          };
        }
      );

      formatter = forAllSystems (_: pkgs: pkgs.nixfmt-tree);
    };
}
