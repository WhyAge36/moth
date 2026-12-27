{
  description = "Moth - a minimal, fast mail client, and its sibling apps";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # Libraries iced/winit load at runtime on Linux (dlopen), so they must be
      # on the library path rather than only linked.
      linuxRuntimeLibs =
        pkgs: with pkgs; [
          wayland
          libxkbcommon
          vulkan-loader
          libGL
          xorg.libX11
          xorg.libXcursor
          xorg.libXi
          xorg.libXrandr
        ];
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          app =
            name:
            pkgs.callPackage ./nix/package.nix {
              app = name;
              runtimeLibs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (linuxRuntimeLibs pkgs);
            };
        in
        rec {
          moth = app "moth";
          silverfish = app "silverfish";
          default = moth;
        }
      );

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
            rust-analyzer
            pkg-config
            cmake # aws-lc-sys (TLS crypto)
          ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (
            pkgs.lib.makeLibraryPath (linuxRuntimeLibs pkgs)
          );
        };
      });

      homeManagerModules = {
        moth = import ./nix/hm-module.nix self;
        silverfish = import ./nix/silverfish-hm.nix self;
        default = {
          imports = [
            self.homeManagerModules.moth
            self.homeManagerModules.silverfish
          ];
        };
      };

      formatter = forAllSystems (pkgs: pkgs.nixfmt-rfc-style);
    };
}
