{
  description = "splice – a Smithay-based tiling Wayland compositor";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs, ... }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
      packageFor = pkgs: pkgs.callPackage ./nix/package.nix { };
      settingsFor = pkgs: pkgs.callPackage ./nix/settings.nix { };
    in
    {
      packages = forAllSystems (system:
        let package = packageFor nixpkgs.legacyPackages.${system};
        in {
          default = package;
          splice = package;
          splice-settings = settingsFor nixpkgs.legacyPackages.${system};
        });

      # `nix flake check`: both packages build, clippy is silent and the unit tests pass. The nested smoke
      # tests (`tests/run-smoke`) are not among them.
      checks = forAllSystems (system:
        let pkgs = nixpkgs.legacyPackages.${system};
        in {
          inherit (self.packages.${system}) splice splice-settings;
          rust = pkgs.callPackage ./nix/checks.nix { inherit (self.packages.${system}) splice splice-settings; };
        });

      devShells = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in {
          # Everything `cargo build`, `cargo test` and `cargo clippy` need, plus the runtime
          # libraries so that the nested compositor (`cargo run`) finds EGL, xkbcommon and libinput.
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.default.unwrapped self.packages.${system}.splice-settings ];
            # patchelf: scripts/dev-install gives the binaries it builds the package's library path.
            packages = with pkgs; [ clippy rustfmt rust-analyzer patchelf ];
            # bindgen (pipewire-sys) needs libclang.
            LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
            SPLICE_RUNTIME_LIBS = self.packages.${system}.default.runtimeLibraryPath;
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
              wayland
              libxkbcommon
              libinput
              libglvnd
              libgbm
              libdrm
              pipewire
              linux-pam
              libx11
              libxcursor
              libxrandr
              libxi
              # winit 0.31 (smithay master) opens it for the nested backend.
              libxfixes
            ]);
          };

          # The default shell plus what the nested smoke tests in `tests/` drive the compositor with:
          # `nix develop .#smoke -c tests/run-smoke`.
          smoke = pkgs.mkShell {
            inputsFrom = [ self.devShells.${system}.default ];
            inherit (self.devShells.${system}.default) LIBCLANG_PATH;
            # libXext: XShape for the overlay's X11 client (tests/x11_overlay.py).
            LD_LIBRARY_PATH = self.devShells.${system}.default.LD_LIBRARY_PATH + ":" + pkgs.lib.makeLibraryPath [ pkgs.libxext ];
            # The shell's font (as the module installs it) and a fallback, as in nix/checks.nix: the tests click at
            # places the font's line heights set, whether the host has the font installed or not.
            FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.nerd-fonts.jetbrains-mono pkgs.dejavu_fonts ]; };
            packages = with pkgs; [
              # dbus and gi: the stand-ins for BlueZ and a media player (tests/fake_bluez.py, tests/fake_mpris.py)
              (python3.withPackages (ps: [ ps.dbus-python ps.pygobject3 ]))
              xorg-server # Xvfb
              xdotool
              imagemagick
              grim
              swaybg
              wl-clipboard
              xclip
              xterm
              xeyes
              xev
              swayidle
              wlopm
              wlr-randr
              systemd # busctl
              procps # pkill
              # portal_smoke: a private PipeWire graph that gst-launch reads the screen cast from.
              pipewire
              wireplumber
              gst_all_1.gstreamer
            ];
            # The built-in lock screen's test brings its own PAM service (pam_exec), never a real account.
            SPLICE_TEST_PAM_MODULES = "${pkgs.linux-pam}/lib/security";
            # pipewiresrc, videoconvert and pngenc for the portal test.
            GST_PLUGIN_SYSTEM_PATH_1_0 = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" (with pkgs; [
              pipewire
              gst_all_1.gstreamer
              gst_all_1.gst-plugins-base
              gst_all_1.gst-plugins-good
            ]);
          };
        });

      overlays.default = final: _prev: {
        splice = packageFor final;
        splice-settings = settingsFor final;
      };

      nixosModules.default = import ./nix/module.nix { inherit self; };
      nixosModules.splice = self.nixosModules.default;
    };
}
