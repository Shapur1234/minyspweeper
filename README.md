# Minysweeper

A Minesweeper-like game written in Rust.

## Workspace Layout

| Crate                 | Purpose                                  |
| :-------------------- | :--------------------------------------- |
| `minysweeper_gui`     | Native and WebAssembly Iced GUI          |
| `minysweeper_board`   | Board representation and core game logic |
| `minysweeper_pattern` | Board pattern matching                   |
| `minysweeper_solver`  | Mine probability and constraint solver   |

## Building & Running (Nix Flake)

- Build native GUI binary: `nix build .#native` (or `nix build`)
- Build WebAssembly/Trunk bundle: `nix build .#web`
- Run native Wayland GUI: `nix run .#native` (or `nix run`)
- Host WebAssembly app locally (`miniserve`): `nix run .#web`
- Run all flake checks (native build/tests, Trunk web build, `clippy` native + wasm, `rustfmt`, `cargo-audit`): `nix flake check`
- Enter dev shell: `nix develop` (inside the shell, `cargo run` defaults to `minysweeper_gui`, and `trunk build` / `trunk serve` work offline using `Trunk.toml`)

---

## Research Report: Compact Board Storage & Single-Pass Adjacency Computation

This report surveys memory-efficient representations for Minesweeper minefields ($\le 1\text{ bit/tile}$) and algorithms for computing 8-neighbor mine counts on the fly or in a single pass through a 2D array.

### 1. Memory-Efficient Board Representations ($\le 1\text{ bit/tile}$)

#### 1.1 Theoretical Lower Bound ($< 1\text{ bit/tile}$)

For a board of $N = W \times H$ cells containing exactly $K$ mines (density $p = K / N$), the number of distinct mine placements is $\binom{N}{K}$. By Shannon's source coding theorem, any lossless representation requires at least:

$$\left\lceil \log_2 \binom{N}{K} \right\rceil \approx N \cdot H_2(p) \text{ bits}, \qquad H_2(p) = -p\log_2 p - (1-p)\log_2(1-p)$$

For classic Minesweeper densities, the minefield alone has less than 1 bit of entropy per tile:

| Preset       | Dimensions ($W \times H$)   | Mines ($K$) | Density ($p$) | Lower Bound ($H_2(p)$)   | Total Lower Bound                          |
| :----------- | :-------------------------- | :---------- | :------------ | :----------------------- | :----------------------------------------- |
| Beginner     | $9 \times 9$ ($81$)         | $10$        | $12.3\%$      | $0.539\text{ bits/tile}$ | $44\text{ bits}$ ($6\text{ B}$)            |
| Intermediate | $16 \times 16$ ($256$)      | $40$        | $15.6\%$      | $0.625\text{ bits/tile}$ | $160\text{ bits}$ ($20\text{ B}$)          |
| Expert       | $30 \times 16$ ($480$)      | $99$        | $20.6\%$      | $0.734\text{ bits/tile}$ | $353\text{ bits}$ ($45\text{ B}$)          |
| Sparse Giant | $1000 \times 1000$ ($10^6$) | $50{,}000$  | $5.0\%$       | $0.286\text{ bits/tile}$ | $286{,}000\text{ bits}$ ($35.8\text{ KB}$) |

> **Note on total game state:** The minefield itself takes $\le 1\text{ bit/tile}$ when adjacency counts are computed on the fly instead of stored (storing precomputed counts `0..=8` naively costs $4\text{ bits/tile}$ or $1\text{ byte/tile}$). During active play, per-tile visibility/flag state (`Hidden`, `Flagged`, `Revealed`) still needs ~1.58–2 bits/tile (e.g., two additional bitboards: `revealed` and `flagged`).

#### 1.2 Candidate Data Structures

| Structure                       | Space (bits/tile)                                            | Random `is_mine(x, y)`       | Neighborhood / Bulk Ops                 | Best Use Case                                                                       |
| :------------------------------ | :----------------------------------------------------------- | :--------------------------- | :-------------------------------------- | :---------------------------------------------------------------------------------- |
| **Flat Bitboard (`Vec<u64>`)**  | $1.0$                                                        | $O(1)$ (1 shift + mask)      | Excellent (SWAR / SIMD / `count_ones`)  | Standard & large boards (up to $10^7+$ cells); best speed/simplicity ratio          |
| **Row-Padded Bitboard**         | $1.0 + \text{pad}$                                           | $O(1)$                       | Best (no row-wrap masks, aligned rows)  | Fast SWAR / `u32`/`u64` per-row popcount when $W \le 64$ or word-aligned            |
| **RRR Succinct Bitvector**      | $H_2(p) + o(1)$                                              | $O(1)$ (block table decode)  | Moderate (decode block, then bit ops)   | Very large boards ($N > 10^5$) needing $< 1\text{ bit/tile}$ with $O(1)$ access     |
| **Elias–Fano (sorted indices)** | $\approx p(2 + \lceil \log_2(1/p) \rceil)$                   | $O(1)$–$O(\log \frac{1}{p})$ | Poor for 2D stencils; good for `select` | Sparse boards ($p < 25\%$), e.g. $p=10\% \Rightarrow \approx 0.53\text{ bits/tile}$ |
| **Roaring Bitmap**              | Sub-linear when $p < 6\%$                                    | $O(\log C)$                  | Good set ops (union/intersect)          | Huge sparse or infinite/chunked worlds                                              |
| **Combinadic Ranking**          | $\approx H_2(p)$ (exact $\lceil \log_2 \binom{N}{K} \rceil$) | $O(K)$                       | Poor                                    | Compact seed/save serialization, not live queries                                   |
| **PRNG Seed + First Click**     | $O(1)$ total ($\approx 0\text{ bits/tile}$)                  | Requires chunk regeneration  | Chunk-local generation                  | Infinite/procedural boards                                                          |

#### 1.3 Practical Takeaways for `minysweeper_board`

1. **Sub-1-bit storage only pays off at scale:** On an Expert board ($480$ cells), a flat bitboard is $60\text{ B}$ (`[u64; 8]`), whereas the information-theoretic minimum is $45\text{ B}$—a $15\text{ B}$ difference that any succinct index/superblock table (like RRR) immediately exceeds.
2. **Elias–Fano vs. RRR:**
   - **Elias–Fano** beats $1\text{ bit/tile}$ cleanly when mine density $p < 25\%$ and gives $O(1)$ `select(i)` (jump to the $i$-th mine), though `is_mine(idx)` requires scanning the small bucket of matching high-bits.
   - **RRR (Raman–Raman–Rao)** splits the bitvector into small blocks of size $b$ (e.g. $b = 15$ or $63$), storing `(popcount class c, index within class C(b, c))` plus superblock offsets. It achieves $< 1\text{ bit/tile}$ for any $p \ne 0.5$ with $O(1)$ access, making it worthwhile for massive dense-ish boards ($N \gtrsim 10^5$).
3. **1-bit/tile Flat or Row-Padded Bitboard is ideal as the core runtime representation:** At $1\text{ bit/tile}$, $1{,}000{,}000$ cells is only $125\text{ KB}$ (fits in L2 cache), and it directly unlocks single-instruction `POPCNT` and bit-parallel SWAR operations for `minysweeper_pattern` and `minysweeper_solver`.

---

### 2. Computing Adjacency & Neighbor Counts On the Fly and in a Single Pass

#### 2.1 On-the-Fly Single-Tile Count (No Count Table Stored)

Given a 1-bit/tile mine bitboard:

- **Direct 8-probe:** Read the 8 neighbor bits `(x±1, y±1)` directly. Zero extra memory, ~8 bit tests.
- **Row-word `count_ones()` (Hardware `POPCNT`):** If each row fits in a machine word (e.g., `u32` for $W \le 30$ or `u64` for $W \le 62$, with a 1-bit left/right border halo of `0`s):
  1. For rows `y - 1`, `y`, `y + 1`, extract the 3-bit window `(row >> x) & 0b111` (shifted by 1 for the left halo).
  2. Pack the three 3-bit slices into a single integer `(top << 6) | (mid << 3) | bot` (or mask out the center bit `& 0b111_101_111`) and execute **one single `.count_ones()`**.
  - On arbitrary-width bitboards, each row spans at most 2 `u64` words across a 3-bit window, requiring at most 3–6 word reads and `.count_ones()`.

#### 2.2 Single-Pass Full-Board / Streaming Computation

When computing neighbor counts for the whole board (e.g., for flood-filling zero regions, solver initialization, or rendering visible regions) in a **single pass** through the 2D array:

##### A. SWAR (Bit-Parallel Full-Adder Tree on Bitboards)

Instead of iterating cell by cell, process **64 cells simultaneously** per `u64` word in a single pass over the bitboard words:

1. Produce 8 shifted copies of the bitboard (`N`, `S`, `W`, `E`, `NW`, `NE`, `SW`, `SE`).
   - With a 1-bit column halo or `NOT_LEFT_EDGE` / `NOT_RIGHT_EDGE` masks, horizontal shifts never bleed across row boundaries.
   - If the whole board is row-major packed without per-row padding, horizontal shifts mask edge columns; vertical shifts offset by `W` bits (spanning at most 2 words).
2. Sum the 8 bitboards (`0..=8` per cell, or `0..=7` + overflow bit) into **4 bitplanes** (`b0`, `b1`, `b2`, `b3`) using parallel half-adders and full-adders (`^` and `&` only):
   - Full adder: `sum = a ^ b ^ c`, `carry = (a & b) | (c & (a ^ b))`
   - Half adder: `sum = a ^ b`, `carry = a & b`
3. Total work: **~25–30 bitwise instructions per 64 tiles** (< 0.5 instructions/tile!) in one linear pass over the `u64` slice.
4. **Solver/Pattern Bonus:** The resulting bitplanes `(b3, b2, b1, b0)` let `minysweeper_pattern` and `minysweeper_solver` query _"all cells with mine count == k"_ across 64 cells at once via pure bitmasks (e.g. `~b3 & ~b2 & ~b1 & ~b0` finds all `0`-count tiles for instant bit-parallel flood-fill!).

##### B. Single-Pass 2D Sliding Window (Separable 3-Row / Column-Sum Streaming)

If iterating row-by-row over a 2D array to emit counts (or feed a streaming consumer) without storing the whole count grid:

1. Maintain a single `W`-element column-sum buffer `col_sum[x]` storing the sum of the 3 vertical cells `(y - 1, y, y + 1)` in column `x` (2 bits/entry or `u8`), initialized from rows `0` and `1`.
2. As the single top-to-bottom pass advances to row `y`:
   - For each `x`, read `mine(x, y + 1)` once and `mine(x, y - 2)` once (from the bitboard) to update `col_sum[x] += mine(x, y + 1) - mine(x, y - 2)`.
   - Simultaneously maintain a 3-column horizontal accumulator `win` across `x`: `win += col_sum[x + 1] - col_sum[x - 2]`.
   - The 8-neighbor count at `(x, y)` is simply `win - mine(x, y)`.
3. **Complexity:** Every cell is visited in **one pass** with **$O(1)$ arithmetic per cell** (only 4 additions/subtractions, independent of neighborhood radius) and **$O(W)$ auxiliary memory**—no $W \times H$ intermediate buffer required.

##### C. SIMD Vector Byte-Lane Pass (`u8x16` / `u8x32`)

Unpack chunks of a bitboard row into `u8` (`0`/`1`) lanes in SIMD registers, compute the 3-wide horizontal sum (`shr1 + cur + shl1`) with vector byte additions, and keep a 3-row rolling buffer of horizontal sums so each output row is `h_prev + h_cur + h_next - center` in a single pass. Simple, branchless, and portable to WebAssembly SIMD128 as well as x86_64 AVX2/SSE2.

##### D. 2D Prefix Sum (Integral Image) — Trade-off Note

Building a 2D prefix-sum table `P[y][x]` in one pass lets any rectangular window sum be computed in 4 lookups ($O(1)$). However, `P` requires $\lceil \log_2(K+1) \rceil$ bits per tile (`u16` or `u32`), using 16–32× more memory than a 1-bit/tile bitboard, so it is generally counterproductive here compared to SWAR or the $O(W)$ sliding-window pass.

---

### Summary Recommendation for Minysweeper

- **Primary board representation (`minysweeper_board`):** **1-bit/tile bitboard** (`Vec<u64>`, optionally row-padded with a 1-bit halo for branchless neighborhood masking). Optionally support an **Elias–Fano** or **RRR** representation later if exploring giant/sparse boards where $< 1\text{ bit/tile}$ matters.
- **Single-tile / interactive queries:** On-the-fly 3-row `u64`/`u32` masked `count_ones()` directly from the mine bitboard.
- **Bulk / solver / pattern-matching passes (`minysweeper_pattern`, `minysweeper_solver`):** Single-pass **SWAR bit-parallel adder tree** producing count bitplanes `(b3, b2, b1, b0)`, or a single-pass **$O(W)$-space sliding-window stream** when materializing counts row-by-row.
