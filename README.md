# Minysweeper

Minesweeper with SIMD pattern matching, exact SAT/probability solving, and a native/WebAssembly Iced GUI.

**[Play in your browser](https://shapur1234.github.io/minyspweeper/)** · **[Latest release](https://github.com/Shapur1234/minyspweeper/releases/latest)**

## Downloads

| Platform | Binary |
| :--- | :--- |
| Linux (`x86_64`) | [minysweeper-linux-x86_64.tar.gz](https://github.com/Shapur1234/minyspweeper/releases/latest/download/minysweeper-linux-x86_64.tar.gz) |
| Linux (`aarch64`) | [minysweeper-linux-aarch64.tar.gz](https://github.com/Shapur1234/minyspweeper/releases/latest/download/minysweeper-linux-aarch64.tar.gz) |
| Windows (`x86_64`) | [minysweeper-windows-x86_64.zip](https://github.com/Shapur1234/minyspweeper/releases/latest/download/minysweeper-windows-x86_64.zip) |
| Windows (`aarch64`) | [minysweeper-windows-aarch64.zip](https://github.com/Shapur1234/minyspweeper/releases/latest/download/minysweeper-windows-aarch64.zip) |

## Crates & Feature Flags

| Crate             | Feature   | Default | Purpose                                                   |
| :---------------- | :-------- | :------ | :-------------------------------------------------------- |
| `minysweeper_lib` | *(core)*  | Always  | `Board`, nibble grid, flood fill, chording, RNG layout    |
| `minysweeper_lib` | `pattern` | On      | SIMD pattern compiler/scanner, rules, `BuiltinRule`       |
| `minysweeper_lib` | `solver`  | On      | `varisat` backbone and exact/DP mine probability solver   |
| `minysweeper_gui` | `pattern` | On      | Pattern sidebar, live match badges, custom rule editor    |
| `minysweeper_gui` | `solver`  | On      | Mine probability (`0.00..1.00`) heatmap overlay           |

## Controls

- **Left click**: Reveal hidden cell, or chord an open number whose adjacent flags match its clue
- **Right click**: Cycle mark (`Unrevealed -> Flagged -> Question`)
- **Middle click**: Flag obvious mines around an open number

## Building & Testing

- Note: WebAssembly uses `wasm_thread` Web Workers (`SharedArrayBuffer`), which require shared-memory flags ([.cargo/config.toml](.cargo/config.toml)) plus `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp`, and `Cross-Origin-Resource-Policy: same-site` headers ([Trunk.toml](Trunk.toml) and `nix run .#web`).
- `nix run` / `nix build .#native` — run or build native GUI
- `nix run .#web` / `nix build .#web` — serve or build WASM bundle
- `nix flake check` — build, tests, clippy (native + wasm), rustfmt, audit
- `cargo test --workspace` — run all tests (`--no-default-features`, `--features pattern`, `--features solver` supported on both crates)
