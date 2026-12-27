{
  lib,
  stdenv,
  rustPlatform,
  pkg-config,
  aws-lc,
  sqlite,
  patchelf,
  librsvg,
  libicns,
  runtimeLibs ? [ ],
}:

let
  info = {
    name = "Moth";
    description = "A minimal, fast mail client";
    category = "public.app-category.productivity";
  };
in
rustPlatform.buildRustPackage rec {
  pname = "moth";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../assets
    ];
  };

  # Dusk comes from git, pinned by Cargo.lock.
  cargoLock = {
    lockFile = ../Cargo.lock;
    allowBuiltinFetchGit = true;
  };
  cargoBuildFlags = [
    "-p"
    pname
  ];
  cargoTestFlags = cargoBuildFlags;

  # nixpkgs' Rust tooling links C dependencies against nixpkgs' own copies
  # (found through pkg-config) instead of the crates' bundled sources.
  nativeBuildInputs = [
    pkg-config
  ]
  ++ lib.optionals stdenv.hostPlatform.isLinux [ patchelf ]
  ++ lib.optionals stdenv.hostPlatform.isDarwin [
    librsvg
    libicns
  ];
  buildInputs = [
    aws-lc
    sqlite
  ];

  # Linux: a desktop entry and icon. macOS: <Name>.app, with bin/<app>
  # pointing into it, so it starts from Finder, Spotlight and the Dock.
  postInstall =
    if stdenv.hostPlatform.isDarwin then
      ''
        app=$out/Applications/${info.name}.app/Contents
        mkdir -p $app/MacOS $app/Resources .icon
        substitute assets/Info.plist $app/Info.plist \
          --subst-var-by version ${version} \
          --subst-var-by name ${info.name} \
          --subst-var-by exe ${pname} \
          --subst-var-by category ${info.category}
        for size in 16 32 128 256 512 1024; do
          rsvg-convert -w $size -h $size assets/${pname}.svg -o .icon/${pname}_$size.png
        done
        png2icns $app/Resources/${pname}.icns .icon/*.png
        mv $out/bin/${pname} $app/MacOS/${pname}
        ln -s $app/MacOS/${pname} $out/bin/${pname}
      ''
    else
      ''
        install -Dm644 assets/${pname}.desktop $out/share/applications/${pname}.desktop
        install -Dm644 assets/${pname}.svg $out/share/icons/hicolor/scalable/apps/${pname}.svg
      '';

  # winit and wgpu dlopen Wayland, X11 and Vulkan at runtime.
  postFixup = lib.optionalString stdenv.hostPlatform.isLinux ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${pname}
  '';

  meta = {
    inherit (info) description;
    license = lib.licenses.gpl3Plus;
    mainProgram = pname;
    homepage = "https://github.com/WhyAge36/moth";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
