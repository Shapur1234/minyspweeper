# Minysweeper Architecture

## Crate Layout & Feature Graph

```text
minysweeper_lib::board  (always enabled: 4 KiB RawGrid, rules, flood_fill, chord)
  ├── [feature = "pattern"] minysweeper_lib::pattern  (SIMD scanner, PatternRule, BuiltinRule)
  └── [feature = "solver"]  minysweeper_lib::solver   (varisat backbone, exact/DP probability solver)
minysweeper_gui  (mirrors "pattern" and "solver" features; GPUI native Wayland/macOS/Windows, WebGPU/WebGL2 WASM, async kanal worker)
```

`pattern` and `solver` are independent and default-enabled; `board` has zero dependency on either.

---

## 1. Board (`minysweeper_lib::board`)

- **Dimensions & Halo:** Playable boards are `5..=50 × 5..=50` embedded at offset `HALO = 7` inside a `#[repr(align(64))] [[u8; 64]; 64]` grid (`4,096 B`). Each row is one 64-byte cache line (`Simd<u8, 64>`).
- **4+4 Nibble Tile Encoding:**
  - High nibble (`byte >> 4`): immutable truth (`0..=8` safe count, `9` mine, `0xF` out-of-bounds).
  - Low nibble (`byte & 0x0F`): player state (`0..=8` revealed, `9` OOB, `10` unrevealed, `11` question, `12` flagged).
  - Row sanitization is one SIMD mask (`row & Simd::splat(0x0F)`), stripping truth bits in `O(1)`.
- **Algorithms:** 3-row rolling `Simd<u8, 64>` adjacency precomputation, stack-allocated iterative `flood_fill` and `chord`, and uniform Fisher-Yates safe-opening mine relocation.

---

## 2. SIMD Pattern Engine (`minysweeper_lib::pattern`)

- **3-byte `PredicateOp` / 5-byte `PatternTerm`:** `CellPredicate(u16)` (`13` states `0..=12`) lowers in `const fn` to `Never`, `Exact`, `AtMost`, `AtLeast`, `NotExact`, `Range`, `NotRange`, `Bitmask`, or `NotBitmask`. Active terms (`dx, dy in -6..=+6`) sort rarest-first.
- **Flat Storage & Ring Scan:** `DynamicPatternSet` and `PatternRule` pack terms/footprints contiguously. `RowRing` (`[[u8; 80]; 16]`) sanitizes each row at most once across `[min_dy..=max_dy]`, masks out-of-bounds columns immediately in SIMD, and shifts `HALO` out via slice offset `7 + dx`.
- **SIMD Built-ins:** `BuiltinRule::{FloodFill, Chord, FlagClearMines}` run a single-pass 3-row `Simd<u8, 64>` neighbor counter (`BuiltinRule::match_counts` counts all three in one pass) with stack bitset deduplication.

---

## 3. Constraint Solver (`minysweeper_lib::solver`)

1. **Frontier & Components:** Extracts, sorts, and deduplicates inline `[u16; 8]` constraints via a stack lookup array, counts outside clickable tiles, and splits components using a shared flat `CsrGraph` BFS.
2. **Exact Counting & Global DP (`exact`, `dp`, `probability`):** Groups variables into constraint-equivalent classes ordered by BFS over flat `CsrGraph` arrays and counts mine distributions directly via forward-checking MRV backtracking (`MAX_EXACT_NODES = 50_000`). Prefix/suffix DP convolves exact components in normalized log-space against `C(outside, remaining - k)` weights without invoking SAT on normal boards.
3. **Oversized Component Fallback (`sat`, `probability`):** Only components exceeding `MAX_EXACT_NODES` invoke `varisat` backbone probing (sharing discovered models across variables to extract exact `0.0`/`1.0` cells and detect contradictions), split into reduced sub-components for exact retry, and fall back to polarity-diversified bounded SAT sampling clamped to `[0.01, 0.99]` as `CellProbability::Approximate`.

---

## 4. GUI & Offloaded Engine (`minysweeper_gui`)

- **Engine Worker (`engine`):** Owns the authoritative `Board`, compiled `PatternRule`s (including precompiled editor preview rules), and solver on GPUI's `BackgroundExecutor` (background thread pool on native, background Web Workers on cross-origin-isolated WASM, with automatic single-threaded fallback when browser threading APIs are unavailable). The UI sends `EngineRequest`s and receives `BoardReset`, minimal `BoardDelta` tile diffs, sparse pattern highlights, match counts, sparse frontier probabilities, and `Idle` acks over async `kanal` channels drained in batches by a GPUI `cx.spawn` task.
- **UI State (`app`, `setup`, `theme`, `patterns`):** Holds only `BoardView` (`TileVisual` per cell without hidden mine locations), active request tracking for the busy spinner, and display caches. Derives compact `AppTheme` color tokens from the active system appearance (`kdeglobals`/`gtk.css` on Linux, native/browser light-dark appearance everywhere) with WCAG-checked contrast and formats probabilities in `0.00..1.00`.
- **Rendering & Assets (`view::board`, `view::controls`, `view::icons`):** Zero-copy single-element `BoardElement` reads state directly from `MinysweeperView` and renders on the GPU with pre-shaped bold clue digits, per-frame cached probability labels, and atlas-cached SVG vector icons (`assets/icons/*.svg`); self-contained `SliderElement` handles click/drag via GPUI element state, shortcuts use GPUI `actions!`, `assets/icon.svg` provides the web favicon and Linux desktop icon (paired with `assets/minysweeper.desktop`), and WASM registers subsetted Liberation Sans fonts (~78 KB total) rendering via WebGPU with automatic WebGL2 fallback.
