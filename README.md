# Minysweeper

A Minesweeper-like game written in Rust.

## Workspace Layout

| Crate             | Purpose                                                       |
| :---------------- | :------------------------------------------------------------ |
| `minysweeper_lib` | Board representation, game logic, pattern matching, and solver |
| `minysweeper_gui` | Native and WebAssembly Iced GUI                               |

## Building & Running (Nix Flake)

- Build native GUI binary: `nix build .#native` (or `nix build`)
- Build WebAssembly/Trunk bundle: `nix build .#web`
- Run native Wayland GUI: `nix run .#native` (or `nix run`)
- Host WebAssembly app locally (`miniserve`): `nix run .#web`
- Run all flake checks (native build/tests, Trunk web build, `clippy` native + wasm, `rustfmt`, `cargo-audit`): `nix flake check`
- Enter dev shell: `nix develop` (inside the shell, `cargo run` defaults to `minysweeper_gui`, and `trunk build` / `trunk serve` work offline using `Trunk.toml`)
