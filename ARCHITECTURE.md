# Minysweeper Architecture

This document specifies the internal data representation, `std::simd` algorithms, and public API boundaries for the `minysweeper_lib` library crate (`board`, `pattern`, and `solver` modules).

---

## 1. Design Scope & Hardware Alignment

| Parameter                      | Value                                                  | Hardware / Algorithmic Payoff                                                                                           |
| :----------------------------- | :----------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------- |
| **Playable Board Dimensions**  | `5..=50` × `5..=50`                                    | `7 (left halo) + 50 (max width) + 7 (right halo) = 64` exact                                                            |
| **Bounded Pattern Dimensions** | `1..=7` × `1..=7`                                      | Any anchor `(ax, ay)` in `0..7 × 0..7` has `dx, dy in -6..=+6`, fitting inside `HALO = 7` with 1 guard cell to spare    |
| **Cell Storage**               | `1 byte/tile` (`u8`)                                   | High nibble = immutable ground truth (`4` bits); low nibble = player-visible state (`4` bits)                           |
| **Backing Grid Size**          | `64 × 64` bytes (`4,096 B` = `4 KiB`)                  | **1 row = `[u8; 64]` = 1 CPU cache line = 1 `Simd<u8, 64>`**; entire board fits in a single `4 KiB` page (`1/8` of L1d) |
| **Target SIMD Backends**       | AVX2 (`x86-64-v3`), NEON (`+v8.2a`), WASM (`+simd128`) | 100% safe portable `std::simd` (`#![feature(portable_simd)]`), zero target-specific `unsafe` intrinsics                 |

---

## 2. Board Representation (`minysweeper_lib::board`)

### 2.1 Exact `64 × 64` Backing Grid & Halo Geometry (`HALO = 7`)

Every board stores the full `64 × 64` byte grid including its `OutOfBounds` border padding (`#[repr(align(64))] [[u8; 64]; 64]`):

```text
Columns per row ([u8; 64] = 64 bytes exact, 64-byte cache-line aligned):
  [ 0 .. 7 )            Left OutOfBounds halo (7 bytes)
  [ 7 .. 7 + width )    Playable columns x = 0..width (5..=50 bytes, up to 7..57)
  [ 7 + width .. 64 )   Right OutOfBounds halo (7..=52 bytes; at width = 50, [57..64) = 7 bytes)

Rows ([[u8; 64]; 64] = 64 rows exact):
  [ 0 .. 7 )            Top OutOfBounds halo (7 rows)
  [ 7 .. 7 + height )   Playable rows y = 0..height (5..=50 rows, up to 7..57)
  [ 7 + height .. 64 )  Bottom OutOfBounds halo (7..=52 rows; at height = 50, [57..64) = 7 rows)
```

- Playable coordinate `(x, y)` (`0 <= x < width <= 50`, `0 <= y < height <= 50`) maps to `grid[y + 7][x + 7]` (flat offset `((y + 7) << 6) | (x + 7)`).
- For _any_ `1..=7 × 1..=7` pattern and _any_ anchor `(ax, ay)` inside `0..7 × 0..7`, relative offsets satisfy `-6 <= dx <= +6` and `-6 <= dy <= +6`:
  - Minimum accessed index (`x = 0, dx = -6`): `7 - 6 = 1 >= 0`.
  - Maximum accessed index (`x = 49, dx = +6`): `7 + 49 + 6 = 62 < 64`.
  - Indices `0` and `63` (both row and column) remain untouched guard sentinels.
- Valid playable columns (`0..width`) fit comfortably in a `u64` mask with zero overflow risk (`width <= 50 < 64`):
  ```rust
  const fn valid_col_mask(width: u8) -> u64 {
      (1u64 << width) - 1
  }
  ```

### 2.2 1-Byte Tile Encoding (`4 + 4` Nibble Split)

Each byte in `[[u8; 64]; 64]` packs an **immutable ground-truth high nibble** and a **mutable player-visible low nibble**:

```text
  bit:   7   6   5   4 | 3   2   1   0
       +---------------+---------------+
       |  Truth (4b)   |  Player (4b)  |
       +---------------+---------------+
```

#### High Nibble (`byte >> 4`) — Ground Truth (set once when mines are placed)

| Nibble       | Meaning                               | Notes                                                             |
| :----------- | :------------------------------------ | :---------------------------------------------------------------- |
| `0..=8`      | Safe tile with `0..=8` adjacent mines | Precomputed once on board creation                                |
| `9`          | `Mine`                                | Safe tiles and mines are mutually exclusive (`10` states <= `16`) |
| `15` (`0xF`) | `OutOfBounds`                         | Pre-filled across all halo/padding cells (`0xF9`)                 |

#### Low Nibble (`byte & 0x0F`) — Player-Visible State (interval-ordered)

| Nibble  | `PlayerCell` Variant                 | Contiguous Interval Property for SIMD                                      |
| :------ | :----------------------------------- | :------------------------------------------------------------------------- |
| `0..=8` | `Revealed { adjacent_mines: 0..=8 }` | `p <= 8` is `ANY_REVEALED`; `(p - a) <= (b - a)` is `Revealed(a..=b)`      |
| `9`     | `OutOfBounds`                        | `p <= 9` is `WALL_OR_REVEALED` (treats board border like a revealed wall)  |
| `10`    | `Unrevealed`                         | Initial low nibble for every playable tile (`0xA`)                         |
| `11`    | `Question`                           | `(p - 10) <= 1` is `HIDDEN_CLICKABLE` (`Unrevealed \| Question`)           |
| `12`    | `Flagged`                            | `p >= 11` is `ANY_MARKED`; `p >= 10` is `ANY_HIDDEN`                      |

Key single-instruction operations enabled by this encoding:

- **Reveal safe tile `(x, y)` in `O(1)`:** `byte = (byte & 0xF0) | (byte >> 4);` (zero neighbor reads on click).
- **Set mark (`Unrevealed` / `Question` / `Flagged`):** `byte = (byte & 0xF0) | mark_nibble;`.
- **Sanitize an entire 64-byte row to pure player state:**
  ```rust
  let player_row = Simd::<u8, 64>::from_array(grid[gy]) & Simd::splat(0x0F);
  ```
  One aligned 64-byte load + one `vpand` strips all hidden mines and hidden counts across the entire row at once.

### 2.3 Unified `Board`

```mermaid
flowchart LR
    B["Board (owns RawGrid [[u8; 64]; 64]: high + low nibbles)"] -->|"sanitized_row / cell (& 0x0F)"| MP["minysweeper_lib::pattern (SIMD scanner)"]
    B -->|"sanitized_row / cell (& 0x0F)"| MS["minysweeper_lib::solver (constraint solver)"]
```

- `RawGrid` (`#[repr(align(64))] [[u8; 64]; 64]`) keeps its raw bytes private to the `board` module.
- `Board` owns `(Dimensions, RawGrid, GameStatus)` and exposes `new` (via `bon` builder), `dimensions`, `status`, `player_cell`, `true_cell`, `apply(coord, CellAction)`, and `gen`-block iterators `player_cells` / `true_cells`.
- `pattern` and `solver` operate directly on `&Board`.

---

## 3. Core Board Algorithms (`minysweeper_lib::board`)

### 3.1 Single-Pass `Simd<u8, 64>` Adjacency Precomputation

Viewing a temporary mine indicator grid `[[u8; 64]; 64]` (`1` = mine at `[7 + y][7 + x]`, `0` elsewhere) as flat `&[u8; 4096]`:

1. For each row `gy` in `6..=7 + height` (`6..=57`), lanes `7..57` stay strictly inside row `gy` when offset by `-1, 0, +1`:
   ```rust
   let base = gy * 64;
   let h_sum = Simd::<u8, 64>::from_slice(&flat[base - 1 .. base + 63])
       + Simd::<u8, 64>::from_slice(&flat[base .. base + 64])
       + Simd::<u8, 64>::from_slice(&flat[base + 1 .. base + 65]);
   ```
2. Maintain rolling `(h_prev, h_cur, h_next)` across 3 rows to form all playable neighbor counts of row `gy` in one vector pass:
   ```rust
   let center = Simd::<u8, 64>::from_slice(&flat[base .. base + 64]);
   let adj = h_prev + h_cur + h_next - center;
   let truth = center.simd_ne(Simd::splat(0)).select(Simd::splat(9), adj);
   let playable_byte = (truth << Simd::splat(4)) | Simd::splat(10); // high = truth, low = Unrevealed (10)
   let row_bytes = in_bounds_col_mask.select(playable_byte, Simd::splat(0xF9)); // 0xF9 = OutOfBounds
   ```
   All `2,500` playable cells (and halo padding) of a maximum `50 × 50` board initialize in `~50` vector iterations (`< 80 ns`).

### 3.2 Single-Cell Reveal

- **Safe tile (`truth in 0..=8`):** Updates `grid[y + 7][x + 7]` in `O(1)`, decrements `remaining_safe_tiles`, and transitions to `GameStatus::Won` if `remaining_safe_tiles == 0`.
- **Mine (`truth == 9`):** Transitions to `GameStatus::Lost { exploded_at: coord }`.
- Zero-cascade flood filling and chording are driven externally through `minysweeper_lib::pattern`.

---

## 4. Whole-Row Single-Pass SIMD Pattern Matching (`minysweeper_lib::pattern`)

### 4.1 Predicate Representation & Codegen Lowering

Every single-cell pattern constraint over the 13 states (`0..=12`) is a 16-bit bitmask:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPredicate(u16);
```

> **Nightly Codegen Note:** On `rustc 1.102.0-nightly` (`x86-64-v3`), `Simd::<u8, 16>::swizzle_dyn` lowers to scalar `vpextrb`/`vpinsrb` instructions rather than `vpshufb`. Instead, `CompiledPredicate` lowers any `CellPredicate(u16)` in `const fn` into minimal interval operations that compile to single-cycle vector instructions (`vpcmpeqb`, `vpsubb`, `vpminub`, `vpand`, `vpor`):

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredicateOp {
    Exact(u8),                        // v.simd_eq(splat(c)) -> 1 op (covers ~95% of pattern cells)
    AtMost(u8),                       // v.simd_le(splat(hi)) -> 1 op (ANY_REVEALED = <=8, WALL_OR_REVEALED = <=9)
    AtLeast(u8),                      // v.simd_ge(splat(lo)) -> 1 op (ANY_HIDDEN = >=10, ANY_MARKED = >=11)
    Range { lo: u8, len: u8 },        // (v - splat(lo)).simd_le(splat(len)) -> 2 ops (HIDDEN_CLICKABLE = 10..=11)
    NotExact(u8),                     // v.simd_ne(splat(c)) -> 2 ops
    MultiRange { count: u8, ranges: [(u8, u8); 7] }, // union of <=7 disjoint intervals (covers 100% of all 2^13 masks)
}
```

### 4.2 `const` and Runtime Pattern Compilation (`CompiledPattern` & `CompiledPatternSet`)

Both `const` patterns and dynamically constructed `1..=7 × 1..=7` patterns compile through the same `const fn` pipeline into `CompiledPattern<const MAX_TERMS: usize = 49>`:

1. **Wildcard stripping:** `CellPredicate::ANY` cells are dropped (`0` runtime cost). Any `CellPredicate::NONE` cell marks the pattern unsatisfiable (`O(1)` empty scan).
2. **Predicate lowering:** Each active cell's `CellPredicate(u16)` lowers to `PredicateOp` (picking direct or complemented intervals, whichever needs fewer ops).
3. **Selectivity ordering:** Terms `(dx, dy, op)` (`dx, dy in -6..=+6`) are insertion-sorted in `const fn` from rarest to most common state so `Term 0` rejects non-matching rows immediately.
4. **Dihedral symmetry expansion ($D_4$):** `Pattern::symmetries()` expands and deduplicates the up to 8 rotations/reflections in `const fn` into a `CompiledPatternSet` scanned in a single shared pass.

### 4.3 Single-Pass Whole-Row Streaming Scan

Because `dx, dy in -6..=+6`, a 16-slot stack ring buffer (`ring: [[u8; 80]; 16] = 1,280 B`, power-of-two slot mask `& 15`) stores each sanitized `[u8; 64]` row at `ring[slot][0..64]` (`16` trailing overhang bytes `[64..80]` only fall into lanes `>= 51`, which `valid_col_mask` masks out):

- Loading `Simd::<u8, 64>::from_slice(&ring[(gy + dy) & 15][(7 + dx) as usize ..][..64])` (`start = 7 + dx` in `1..=13`, end `<= 77 <= 80`) places `sanitized_row[7 + x + dx]` **directly into SIMD lane `x`** (`0 <= x < width <= 50`)!

```mermaid
flowchart TD
    A["Init stack ring buffer: ring: [[u8; 80]; 16] (1,280 B)"] --> B["Prime initial rows gy = 1..13: ring[gy & 15][0..64] = board.sanitized_row(gy)"]
    B --> C["For y = 0..height (gy = y + 7): load & sanitize row (gy + 6) once into ring[(gy + 6) & 15][0..64]"]
    C --> D["Term 0 (rarest): acc = eval_op(Simd<u8,64>::from_slice(&ring[(gy+dy0)&15][7+dx0..71+dx0]))"]
    D --> E{"Early exit: !acc.any()?"}
    E -- "Yes (skips whole 50-cell row)" --> C
    E -- "No" --> F["Remaining terms i: acc &= eval_op(Simd<u8,64>::from_slice(&ring[(gy+dy_i)&15][7+dx_i..71+dx_i]))"]
    F --> G["row_bits = acc.to_bitmask() & valid_col_mask"]
    G --> H["While row_bits != 0: emit Coord { x: trailing_zeros, y }; row_bits &= row_bits - 1"]
    H --> C
```

Why this is optimal for `50 × 50` + `7 × 7`:

- **Exact 64-byte board rows:** `Board` stores `[u8; 64]` per row (`4 KiB` total) with zero extra row stride; `board.sanitized_row(gy)` is one aligned 64-byte load + `& Simd::splat(0x0F)`.
- **Single read per row:** Each board row is sanitized **once** into `ring`, even when evaluating a `CompiledPatternSet` of dozens of `7 × 7` patterns.
- **Direct lane-to-coordinate mapping:** Slice start `7 + dx` shifts the `HALO = 7` origin out at load time, so lane `x` (`0..50`) is playable column `x`, and `trailing_zeros()` yields `Coord.x` with zero subtraction.

---

## 5. Module Boundaries & Public API Plan (`minysweeper_lib`)

### 5.1 Workspace Dependencies (`Cargo.toml`)

Declared in root `[workspace.dependencies]` with `default-features = false` per `AGENTS.md`:

- `bon` — builder pattern for `Dimensions`, `Coord`, `Board::new`, and pattern builders
- `nutype` — validated domain types (`BoardWidth`, `BoardHeight`, `CoordX`, `CoordY`, `MineCount`, `PatternDim`) with `const_fn` and defaults
- `rand` / `rand_chacha` — deterministic `ChaCha8Rng` mine placement from `Board::builder().seed(...)`
- `thiserror` — typed `PartialEq` error enums per concern

### 5.2 `minysweeper_lib::board` Public API

- **Value types (`types` module):**
  - `BoardWidth` (`nutype` `u8`, `5..=50`, `default = 9`, `const_fn`)
  - `BoardHeight` (`nutype` `u8`, `5..=50`, `default = 9`, `const_fn`)
  - `CoordX` (`nutype` `u8`, `0..=49`, `default = 0`, `const_fn`)
  - `CoordY` (`nutype` `u8`, `0..=49`, `default = 0`, `const_fn`)
  - `Dimensions` (private `width: BoardWidth`, `height: BoardHeight`; `bon::Builder`, `Default`, getters `width()`, `height()`, `cell_count()`)
  - `MineCount` (`nutype` `u8`, `0..=8`, `default = 0`, `const_fn`)
  - `Coord` (private `x: CoordX`, `y: CoordY`; `bon::Builder`, `Default`, getters `x()`, `y()`)
- **Cell & status enums (`state` module):**
  - `PlayerCell`: `Revealed { adjacent_mines: MineCount } | Unrevealed | Question | Flagged | OutOfBounds`
  - `TrueCell`: `Safe { adjacent_mines: MineCount } | Mine | OutOfBounds`
  - `CellMark`: `Unmarked | Flagged | Question`
  - `CellAction`: `Reveal | SetMark(CellMark) | CycleMark`
  - `GameStatus`: `Playing { remaining_safe_tiles: u16, flags_placed: u16 } | Won | Lost { exploded_at: Coord }`
  - `StepOutcome`: `NoChange | Updated { status: GameStatus }`
- **Boards (`board` module):**
  - `Board`:
    - `Board::new` via `#[bon::bon]` (`dimensions`, `mine_count`, `seed: Option<u64>` all optional; places random mines via `ChaCha8Rng` seeded from `seed` or `SysRng`, allowing boards up to `dimensions.cell_count()` mines)
    - `Board::dimensions(&self) -> Dimensions`
    - `Board::status(&self) -> GameStatus`
    - `Board::player_cell(&self, coord: Coord) -> Result<PlayerCell, BoundsError>`
    - `Board::true_cell(&self, coord: Coord) -> Result<TrueCell, BoundsError>`
    - `Board::apply(&mut self, coord: Coord, action: CellAction) -> Result<StepOutcome, BoundsError>`
    - `Board::player_cells(&self) -> impl Iterator<Item = (Coord, PlayerCell)> + '_` (`gen` block)
    - `Board::true_cells(&self) -> impl Iterator<Item = (Coord, TrueCell)> + '_` (`gen` block)
- **Errors (`error` module):**
  - `BoundsError` (`OutOfBounds`) (`#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]`).

### 5.3 `minysweeper_lib::pattern` Public API

- **Predicates (`predicate` module):**
  - `CellPredicate` (`const` constructors: `ANY`, `NONE`, `exact`, `revealed`, `revealed_range`, `ANY_REVEALED`, `WALL_OR_REVEALED`, `HIDDEN_CLICKABLE`, `ANY_MARKED`, `ANY_HIDDEN`, `union`, `intersection`, `complement`)
- **Authoring patterns (`pattern` module):**
  - `Pattern<const W: usize, const H: usize>` (`1 <= W <= 7`, `1 <= H <= 7`, `const fn` grid + anchor constructors, ASCII parser, and `symmetries()`)
  - `DynamicPattern` (runtime-sized `1..=7 × 1..=7` pattern validated via `TryFrom` / `PatternError`)
- **Compiled SIMD scanners (`compiled` & `scan` modules):**
  - `CompiledPattern` (`Copy`, `const fn compile` from `Pattern<W, H>` or `Result<CompiledPattern, PatternError>` from `DynamicPattern`)
    - `scan<'a>(&'a self, board: &'a Board) -> ScanMatches<'a>` (`Iterator<Item = Coord>`)
    - `contains_match(&self, board: &Board) -> bool`
    - `count_matches(&self, board: &Board) -> usize`
  - `CompiledPatternSet<const MAX_PATTERNS: usize = 16>` (and `Vec`-backed `DynamicPatternSet` for large rulebooks)
    - `scan<'a>(&'a self, board: &'a Board) -> SetScanMatches<'a>` (`Iterator<Item = PatternMatch>`)

---

## 6. Verification Strategy

1. **Exhaustive & Oracle Equivalence Unit Tests:**
   - Verify SIMD 3×3 adjacency precomputation against a naive scalar 8-neighbor loop across `5×5`, `9×9` (Beginner), `16×16` (Intermediate), `30×16` (Expert), and `50×50` boards (including corners and all 4 borders).
   - Verify `CompiledPredicate` lowering (`PredicateOp`) for **all $2^{13} = 8,192$ possible `CellPredicate` masks** over values `0..=12`.
   - Verify `CompiledPattern` and `CompiledPatternSet` SIMD `scan` results bit-for-bit against a scalar reference matcher across `1×1`, `3×3`, `5×5`, `7×7`, rectangular `3×7` / `7×2`, off-center anchors (`(0, 0)` and `(6, 6)`), border-overhanging wall patterns, and $D_4$ symmetries.
2. **Workspace & Cross-Target Checks (`nix flake check`):**
   - Native `cargo test --workspace`
   - Native & `wasm32-unknown-unknown` `cargo clippy --all-targets -- --deny warnings` (`pedantic = "warn"`)
   - `cargo fmt --check` (`max_width = 120`, `group_imports = "StdExternalCrate"`)
   - `cargo audit`
