{
  description = "Minysweeper";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    crane.url = "github:ipetkov/crane";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    advisory-db = {
      url = "github:rustsec/advisory-db";
      flake = false;
    };
  };

  outputs = { self, nixpkgs, crane, flake-utils, rust-overlay, advisory-db, ... }:
    flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ] (system:
      let
        mkPkgs =
          { extraOverlays ? [ ], ... }@args:
          import nixpkgs (
            {
              localSystem = system;
              overlays = [ (import rust-overlay) ] ++ extraOverlays;
            }
            // builtins.removeAttrs args [ "extraOverlays" ]
          );

        pkgs = mkPkgs { };
        inherit (pkgs) lib;

        cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
        cargoLock = builtins.fromTOML (builtins.readFile ./Cargo.lock);
        pname = "minysweeper";
        guiPname = "minysweeper_gui";
        inherit (cargoToml.workspace.package) version;
        wasmTarget = "wasm32-unknown-unknown";
        nativeTarget = pkgs.stdenv.hostPlatform.rust.rustcTarget;
        clippyExtraArgs = "--all-targets -- --deny warnings";

        mkToolchain = { extensions ? [ "rust-src" ], targets, }:
          p: p.rust-bin.selectLatestNightlyWith (
            toolchain: toolchain.default.override {
              inherit extensions targets;
            }
          );

        mkCrane =
          targetPkgs: toolchain:
          (crane.mkLib targetPkgs).overrideScope (
            _final: _prev: {
              cargo = toolchain;
              clippy = toolchain;
              rustc = toolchain;
              rustfmt = toolchain;
            }
          );

        rustToolchain = mkToolchain
          {
            extensions = [
              "rust-analyzer"
              "rust-src"
            ];
            targets = [
              nativeTarget
              wasmTarget
            ];
          }
          pkgs;

        craneLib = mkCrane pkgs rustToolchain;

        wasmBindgenCli =
          let
            wasmBindgenVersion = (lib.findFirst (pkg: pkg.name == "wasm-bindgen") (throw "wasm-bindgen missing from Cargo.lock") cargoLock.package).version;
            wasmBindgenAttr = "wasm-bindgen-cli_${lib.replaceStrings [ "." ] [ "_" ] wasmBindgenVersion}";
          in
            pkgs.${wasmBindgenAttr} or (throw "${wasmBindgenAttr} is not available in nixpkgs for Cargo.lock wasm-bindgen ${wasmBindgenVersion}");

        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            (craneLib.fileset.commonCargoSources ./.)
            (lib.fileset.maybeMissing ./.cargo)
            (lib.fileset.maybeMissing ./.rustfmt.toml)
            (lib.fileset.maybeMissing ./Trunk.toml)
            ./minysweeper_gui/index.html
            ./minysweeper_gui/assets
          ];
        };

        cargoVendorDir = craneLib.vendorMultipleCargoDeps {
          inherit (craneLib.findCargoFiles src) cargoConfigs;
          cargoLockList = [
            ./Cargo.lock
            "${rustToolchain.passthru.availableComponents.rust-src}/lib/rustlib/src/rust/library/Cargo.lock"
          ];
        };

        commonBaseArgs = {
          inherit src cargoVendorDir version;
          strictDeps = true;
        };

        linuxRuntimeLibsFor = p: with p; [
          fontconfig
          freetype
          libxkbcommon
          vulkan-loader
          wayland
        ];

        gpuiD3d11Shaders = pkgs.runCommand "${pname}-gpui-d3d11-shaders" {
          nativeBuildInputs = [ pkgs.vkd3d ];
        } ''
          hlsl="$(find -L "${cargoVendorDir}" -path '*/gpui_renderer_d3d11-*/src/shaders.hlsl' | head -n 1)"
          if [ -z "$hlsl" ]; then
            echo "gpui_renderer_d3d11 shaders.hlsl not found in cargoVendorDir" >&2
            exit 1
          fi
          mkdir -p "$out"
          for mod in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
            vkd3d-compiler -x hlsl -b dxbc-tpf -p vs_4_1 -e "''${mod}_vertex" -o "$out/''${mod}_vs.cso" "$hlsl"
            vkd3d-compiler -x hlsl -b dxbc-tpf -p ps_4_1 -e "''${mod}_fragment" -o "$out/''${mod}_ps.cso" "$hlsl"
          done
        '';

        platformDepsFor =
          p:
          let
            platform = p.stdenv.hostPlatform;
            linuxRuntimeLibs = linuxRuntimeLibsFor p;
          in
          {
            nativeBuildInputs = lib.optionals platform.isLinux [
              p.pkgsBuildHost.pkg-config
              p.pkgsBuildHost.patchelf
            ];
            buildInputs = lib.optionals platform.isLinux linuxRuntimeLibs
              ++ lib.optionals platform.isMinGW [ p.windows.pthreads ]
              ++ lib.optionals platform.isDarwin [ p.apple-sdk ];
            extraEnv = lib.optionalAttrs platform.isMinGW {
              GPUI_SHADERS_DIR = gpuiD3d11Shaders;
            };
            postInstall = lib.optionalString platform.isLinux ''
              install -Dm644 minysweeper_gui/assets/icon.svg "$out/share/icons/hicolor/scalable/apps/${pname}.svg"
              install -Dm644 minysweeper_gui/assets/minysweeper.desktop "$out/share/applications/${pname}.desktop"
            '';
            postFixup = lib.optionalString platform.isLinux ''
              patchelf --add-rpath "${lib.makeLibraryPath linuxRuntimeLibs}" "$out/bin/${guiPname}"
            '';
          };

        mkGuiFrom = { targetPkgs, targetCraneLib, description, extraCargoArgs ? { }, }:
          let
            targetDeps = platformDepsFor targetPkgs;
            commonArgs =
              commonBaseArgs
              // {
                pname = guiPname;
                cargoExtraArgs = "--package=${guiPname}";
                CARGO_BUILD_TARGET = targetPkgs.stdenv.hostPlatform.rust.rustcTarget;
                CARGO_PROFILE_RELEASE_STRIP = "symbols";
                doCheck = false;
                inherit (targetDeps) buildInputs nativeBuildInputs;
              }
              // targetDeps.extraEnv
              // extraCargoArgs;
            artifacts = targetCraneLib.buildDepsOnly commonArgs;
          in
          targetCraneLib.buildPackage (
            commonArgs
            // {
              cargoArtifacts = artifacts;
              inherit (targetDeps) postInstall postFixup;
              meta.description = description;
            }
          );

        mkCrossGui = { crossSystem, extraOverlays ? [ ], description, ... }:
          let
            targetPkgs = mkPkgs {
              inherit crossSystem extraOverlays;
            };
            rustTarget = targetPkgs.stdenv.hostPlatform.rust.rustcTarget;
            targetToolchain = mkToolchain { targets = [ rustTarget ]; } pkgs;
          in
          mkGuiFrom {
            inherit targetPkgs description;
            targetCraneLib = mkCrane targetPkgs targetToolchain;
          };

        nativePlatformDeps = platformDepsFor pkgs;
        nativeRuntimeLibs = lib.optionals pkgs.stdenv.hostPlatform.isLinux (linuxRuntimeLibsFor pkgs);

        nativeDevArgs = commonBaseArgs // {
          inherit pname;
          cargoExtraArgs = "--workspace";
          CARGO_BUILD_TARGET = nativeTarget;
          CARGO_PROFILE = "";
          inherit (nativePlatformDeps) buildInputs nativeBuildInputs;
        };

        cargoArtifactsDev = craneLib.buildDepsOnly nativeDevArgs;

        minysweeperGuiNative = mkGuiFrom {
          targetPkgs = pkgs;
          targetCraneLib = craneLib;
          description = "Minysweeper native GUI";
        };

        targetConfigs = {
          linux-x86_64 = {
            nativeOn = "x86_64-linux";
            crossSystem = "x86_64-linux";
            description = "Minysweeper Linux x86_64 GUI";
          };
          linux-aarch64 = {
            nativeOn = "aarch64-linux";
            crossSystem = "aarch64-linux";
            description = "Minysweeper Linux aarch64 GUI";
          };
          windows-x86_64 = {
            crossSystem = lib.systems.examples.mingw-msvcrt-x86_64;
            description = "Minysweeper Windows x86_64 GUI";
          };
          windows-aarch64 = {
            crossSystem = lib.systems.examples.mingw-ucrt-aarch64;
            # nixpkgs' llvm-windres for aarch64-w64-mingw32 misses mingw_w64_headers on winpthreads' RC step
            extraOverlays = [
              (
                _final: prev: {
                  windows = prev.windows // {
                    pthreads = prev.windows.pthreads.overrideAttrs (old: {
                      makeFlags = (old.makeFlags or [ ]) ++ [
                        "RCFLAGS=-I${prev.windows.mingw_w64_headers}/include"
                      ];
                    });
                  };
                }
              )
            ];
            description = "Minysweeper Windows aarch64 GUI";
          };
          darwin-aarch64 = {
            nativeOn = "aarch64-darwin";
            crossSystem = "aarch64-darwin";
            # nixpkgs' apple-sdk/libsbuf fails to build when cross-compiled from Linux
            darwinOnly = true;
            description = "Minysweeper macOS aarch64 GUI";
          };
        };

        crossPackages = lib.mapAttrs (_: cfg: if (cfg.nativeOn or null) == system then minysweeperGuiNative else mkCrossGui cfg)
          (lib.filterAttrs (_: cfg: !(cfg.darwinOnly or false) || pkgs.stdenv.hostPlatform.isDarwin) targetConfigs);

        wasmArgs = commonBaseArgs // {
          pname = "${pname}-gui-wasm";
          cargoExtraArgs = "--package=${guiPname}";
          CARGO_BUILD_TARGET = wasmTarget;
        };

        cargoArtifactsWasm = craneLib.buildDepsOnly (
          wasmArgs
          // {
            doCheck = false;
          }
        );

        minysweeperGuiWeb = craneLib.buildTrunkPackage (
          wasmArgs
          // {
            pname = "${pname}-gui-web";
            cargoArtifacts = cargoArtifactsWasm;
            trunkIndexPath = "./minysweeper_gui/index.html";
            wasm-bindgen-cli = wasmBindgenCli;
          }
        );

        serveWeb = pkgs.writeShellApplication {
          name = "${pname}-web";
          runtimeInputs = [ pkgs.miniserve ];
          text = ''
            exec miniserve "${minysweeperGuiWeb}" --index index.html \
              --header "Cross-Origin-Opener-Policy:same-origin" \
              --header "Cross-Origin-Embedder-Policy:require-corp" \
              --header "Cross-Origin-Resource-Policy:same-site" \
              "$@"
          '';
          meta.description = "Serve the Minysweeper WebAssembly GUI locally";
        };

        mkApp = drv: (flake-utils.lib.mkApp { inherit drv; }) // { inherit (drv) meta; };
      in
      {
        checks = {
          minysweeper-native = minysweeperGuiNative;
          minysweeper-web = minysweeperGuiWeb;

          minysweeper-test = craneLib.cargoTest (
            nativeDevArgs
            // {
              cargoArtifacts = cargoArtifactsDev;
            }
          );

          minysweeper-clippy = craneLib.cargoClippy (
            nativeDevArgs
            // {
              cargoArtifacts = cargoArtifactsDev;
              cargoClippyExtraArgs = clippyExtraArgs;
            }
          );

          minysweeper-clippy-wasm = craneLib.cargoClippy (
            wasmArgs
            // {
              cargoArtifacts = cargoArtifactsWasm;
              cargoClippyExtraArgs = clippyExtraArgs;
            }
          );

          minysweeper-fmt = craneLib.cargoFmt (commonBaseArgs // { inherit pname; });

          minysweeper-audit = craneLib.cargoAudit {
            inherit pname version src advisory-db;
          };
        };

        packages = crossPackages // {
          default = minysweeperGuiNative;
          native = minysweeperGuiNative;
          web = minysweeperGuiWeb;
        };

        apps = {
          default = mkApp minysweeperGuiNative;
          native = mkApp minysweeperGuiNative;
          web = mkApp serveWeb;
        };

        devShells.default = craneLib.devShell (
          {
            checks = self.checks.${system};

            packages = with pkgs; [
              rustToolchain
              rust-analyzer
              trunk
              wasmBindgenCli
              binaryen
              miniserve
              cargo-audit
            ];

            CARGO_BUILD_TARGET = nativeTarget;
            TRUNK_SKIP_VERSION_CHECK = "true";
          }
          // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            LD_LIBRARY_PATH = lib.makeLibraryPath nativeRuntimeLibs;
          }
        );
      }
    );
}
