{
  description = "Moth - a minimal, fast mail client";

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
      packages = forAllSystems (pkgs: rec {
        moth = pkgs.callPackage ./nix/package.nix {
          runtimeLibs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (linuxRuntimeLibs pkgs);
        };
        default = moth;
      });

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

      homeManagerModules = rec {
        moth = import ./nix/hm-module.nix self;
        default = moth;
      };

      formatter = forAllSystems (pkgs: pkgs.nixfmt-rfc-style);
    };
}
