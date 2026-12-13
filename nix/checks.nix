# What `nix flake check` runs besides building the packages: the formatting, clippy and the unit tests of
# the whole workspace (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
# `cargo test --workspace`), in the sandbox.
{
  lib,
  rustPlatform,
  clippy,
  rustfmt,
  fontconfig,
  makeFontsConf,
  dejavu_fonts,
  nerd-fonts,
  splice,
  splice-settings,
}:

rustPlatform.buildRustPackage {
  pname = "splice-checks";
  inherit (splice.unwrapped) version LIBCLANG_PATH;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../rustfmt.toml
      ../src
      ../crates
      ../vendor/smithay
      ../vendor/smithay-drm-extras
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = splice.unwrapped.nativeBuildInputs ++ splice-settings.nativeBuildInputs ++ [ clippy rustfmt ];
  buildInputs = splice.unwrapped.buildInputs ++ splice-settings.buildInputs;
  # splice-ui's tests draw text: fc-match, the shell's font (as the module installs it) and a fallback.
  nativeCheckInputs = [ fontconfig ];
  FONTCONFIG_FILE = makeFontsConf { fontDirectories = [ nerd-fonts.jetbrains-mono dejavu_fonts ]; };

  # The development profile, as in `nix develop`: nothing here is installed.
  buildPhase = ''
    runHook preBuild
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --offline -j "$NIX_BUILD_CORES" -- -D warnings
    runHook postBuild
  '';

  checkPhase = ''
    runHook preCheck
    cargo test --workspace --offline -j "$NIX_BUILD_CORES"
    runHook postCheck
  '';

  installPhase = ''
    runHook preInstall
    touch $out
    runHook postInstall
  '';

  dontFixup = true;
}
