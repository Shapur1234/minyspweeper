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

  outputs = { self, nixpkgs, crane, flake-utils, rust-overlay, advisory-db, ... }: flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" ] (
    system:
    let
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ (import rust-overlay) ];
      };
      inherit (pkgs) lib;

      rustToolchainFor = p: p.rust-bin.selectLatestNightlyWith (toolchain: toolchain.default.override {
        extensions = [ "rust-analyzer" "rust-src" ];
        targets = [ "wasm32-unknown-unknown" ];
      }
      );
      rustToolchain = rustToolchainFor pkgs;

      craneLib = (crane.mkLib pkgs).overrideToolchain rustToolchainFor;

      cargoLock = builtins.fromTOML (builtins.readFile ./Cargo.lock);
      wasmBindgenCli =
        let
          wasmBindgenVersion = (lib.findFirst (pkg: pkg.name == "wasm-bindgen") (throw "wasm-bindgen missing from Cargo.lock") cargoLock.package).version;
          wasmBindgenAttr = "wasm-bindgen-cli_${lib.replaceStrings [ "." ] [ "_" ] wasmBindgenVersion}";
        in
          pkgs.${wasmBindgenAttr} or (throw "${wasmBindgenAttr} is not available in nixpkgs for Cargo.lock wasm-bindgen ${wasmBindgenVersion}");

      unfilteredRoot = ./.;
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          (craneLib.fileset.commonCargoSources unfilteredRoot)
          (lib.fileset.maybeMissing ./.cargo)
          (lib.fileset.maybeMissing ./.rustfmt.toml)
          (lib.fileset.maybeMissing ./Trunk.toml)
          ./minysweeper_gui/index.html
        ];
      };

      cargoVendorDir = craneLib.vendorMultipleCargoDeps {
        inherit (craneLib.findCargoFiles src) cargoConfigs;
        cargoLockList = [
          ./Cargo.lock
          "${rustToolchain.passthru.availableComponents.rust-src}/lib/rustlib/src/rust/library/Cargo.lock"
        ];
      };

      nativeTarget = pkgs.stdenv.hostPlatform.rust.rustcTarget;

      nativeRuntimeLibs = with pkgs; [
        wayland
        libxkbcommon
        vulkan-loader
      ];

      commonNativeArgs = {
        inherit src cargoVendorDir;
        strictDeps = true;
        cargoExtraArgs = "--workspace";
        CARGO_BUILD_TARGET = nativeTarget;
        buildInputs = nativeRuntimeLibs;
        nativeBuildInputs = [ pkgs.pkg-config ];
      };

      nativeReleaseArgs = commonNativeArgs // {
        pname = "minysweeper";
        version = "0.1.0";
        CARGO_PROFILE_RELEASE_STRIP = "symbols";
        nativeBuildInputs = commonNativeArgs.nativeBuildInputs ++ [ pkgs.makeWrapper ];
      };

      cargoArtifacts = craneLib.buildDepsOnly (
        nativeReleaseArgs
        // {
          doCheck = false;
        }
      );

      minysweeperGuiNative = craneLib.buildPackage (
        nativeReleaseArgs
        // {
          pname = "minysweeper_gui";
          inherit cargoArtifacts;
          doCheck = false;
          postInstall = ''
            wrapProgram "$out/bin/minysweeper_gui" \
              --prefix LD_LIBRARY_PATH : "${lib.makeLibraryPath nativeRuntimeLibs}"
          '';
          meta.description = "Minysweeper native Wayland GUI";
        }
      );

      nativeDevArgs = commonNativeArgs // {
        pname = "minysweeper";
        version = "0.1.0";
        CARGO_PROFILE = "";
      };

      cargoArtifactsDev = craneLib.buildDepsOnly nativeDevArgs;

      wasmArgs = {
        inherit src cargoVendorDir;
        strictDeps = true;
        pname = "minysweeper-gui-wasm";
        version = "0.1.0";
        cargoExtraArgs = "--package=minysweeper_gui";
        CARGO_BUILD_TARGET = "wasm32-unknown-unknown";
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
          pname = "minysweeper-gui-web";
          cargoArtifacts = cargoArtifactsWasm;
          trunkIndexPath = "./minysweeper_gui/index.html";
          wasm-bindgen-cli = wasmBindgenCli;
        }
      );

      serveWeb = pkgs.writeShellApplication {
        name = "minysweeper-web";
        runtimeInputs = [ pkgs.miniserve ];
        text = ''
          exec miniserve "${minysweeperGuiWeb}" --index index.html "$@"
        '';
        meta.description = "Serve the Minysweeper WebAssembly GUI locally";
      };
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
            cargoClippyExtraArgs = "--all-targets -- --deny warnings";
          }
        );

        minysweeper-clippy-wasm = craneLib.cargoClippy (
          wasmArgs
          // {
            cargoArtifacts = cargoArtifactsWasm;
            cargoClippyExtraArgs = "--all-targets -- --deny warnings";
          }
        );

        minysweeper-fmt = craneLib.cargoFmt {
          pname = "minysweeper";
          version = "0.1.0";
          inherit src;
        };

        minysweeper-audit = craneLib.cargoAudit {
          pname = "minysweeper";
          version = "0.1.0";
          inherit src advisory-db;
        };
      };

      packages = {
        default = minysweeperGuiNative;
        native = minysweeperGuiNative;
        web = minysweeperGuiWeb;
      };

      apps = {
        default = (flake-utils.lib.mkApp { drv = minysweeperGuiNative; }) // {
          inherit (minysweeperGuiNative) meta;
        };
        native = (flake-utils.lib.mkApp { drv = minysweeperGuiNative; }) // {
          inherit (minysweeperGuiNative) meta;
        };
        web = (flake-utils.lib.mkApp { drv = serveWeb; }) // {
          inherit (serveWeb) meta;
        };
      };

      devShells.default = craneLib.devShell {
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
        LD_LIBRARY_PATH = lib.makeLibraryPath nativeRuntimeLibs;
        TRUNK_SKIP_VERSION_CHECK = "true";
      };
    }
  );
}
