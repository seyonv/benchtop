# tbtui task browsing redesign

Date: 2026-09-10
Status: approved, ready to implement
Scope: `tbtui/src/{data,app,ui,highlight}.rs`. No change to `tbrun.py`.

## The problem

Browsing tasks in `tbrun start` is slow, and for some benchmarks it is
useless.

1. **The task list shows an identifier and nothing else.** On
   `terminal-bench` a name like `prove-plus-comm` is at least a hint. On
   `humanevalfix` the names are `python-0` … `python-163`: 164 rows that
   say nothing. Finding a task means arrowing onto every row and reading
   the detail pane.
2. **`instruction.md` is rendered in `DIM` (`#878787`)** — the least
   readable color in the theme, given to the single most important piece
   of text on the screen.
3. **The metadata block leads the describe tab.** complexity, category,
   tags, est. time and resources occupy the top of the pane; the task
   description and `instruction.md` are pushed below them.
4. **Most of a task's files are unreachable from the detail pane.** The
   `tests` / `solution` / `env` tabs dump the bodies of `tests/`,
   `solution/` and `environment/` respectively. `instruction.md`,
   `task.toml` and `README.md` appear in no tab at all. The env tab
   prints a listing of every file and then a hint to press `f` — a
   separate fullscreen overlay — to actually read them.
5. **Reading anything means `^d` / `^u`.** Every tab is one long scroll
   with no structure and no way to jump.

Two data facts constrain the fix:

- **`humanevalfix` task.toml has no `[task] description`.** The only
  text that distinguishes its tasks is the function signature inside
  `instruction.md` (`def below_zero(operations: List[int]) -> bool`,
  `def max_fill(grid, capacity)`, `def incr_list(l: list)`). There are no
  docstrings; the signature is the whole signal.
- **`humanevalfix` writes `memory = '2G'`, not `memory_mb`,** and omits
  `allow_internet`. That is why the env tab reads `1 cpu, ? MB ram,
  internet ?`.

## Design

### 1. `data.rs` — a summary per task, and correct resources

`TaskMeta` gains one field:

```rust
pub summary: String,   // the gloss shown in the task list column
```

Computed at scan time by a pure function:

```rust
pub fn derive_summary(description: &str, instruction: &str) -> String
```

with this precedence:

1. `description` if non-empty, trimmed and newline-collapsed.
   (`terminal-bench` always takes this branch.)
2. Else, if `instruction` contains a line matching
   `^\s*(def|fn|func|function)\s+\w+\s*\(`, that signature leads —
   trimmed of a trailing `:` or `{` — followed by ` — ` and the first
   prose paragraph. Signature first is deliberate: the list column
   truncates from the right, and the signature is the half that
   distinguishes one `humanevalfix` task from another.
3. Else the first non-empty prose paragraph of `instruction`, with its
   lines joined by a space.
4. Else the empty string.

"Prose paragraph" means the run of non-empty lines starting at the first
non-empty line that is not a markdown heading (`#`) and not indented.

**Resources.** A new pure helper:

```rust
pub fn parse_memory_mb(v: Option<&toml::Value>) -> Option<i64>
```

reads `memory_mb` as an integer when present, else parses a `memory`
string with a `G`/`g`/`M`/`m` suffix (`'2G'` → 2048, `'512M'` → 512, a
bare number → that number of MB). `allow_internet` keeps rendering `?`
when the key is genuinely absent; inventing a default would be a lie
about what the task declares.

**`TaskFiles` collapses to its listing.**

```rust
pub struct TaskFiles {
    pub listing: Vec<(String, u64)>,   // every file: relpath, size
}
```

The `tests`, `solution` and `environment` body vectors and the code that
fills them (`collect_files`, `push_file`, the top-level-variant loop) are
deleted along with the tabs they fed. Every one of those files already
appears in `listing`, and the files tab reads bodies lazily through the
existing `read_task_file`, so selecting a task no longer eagerly reads up
to 200 KB per file.

Listing order becomes `instruction.md` first, `task.toml` second, then
everything else alphabetically — the order you want to read a task in.

### 2. `app.rs` — two tabs and an explicit focus

```rust
pub enum DetailTab { Describe, Files }      // was Describe|Tests|Solution|Env
pub enum Focus     { List, Detail }
```

`tests` / `solution` / `env` stop being tabs because the files tab lists
every file they contained, plus the ones they did not.

**List focus** (the default) is today's behaviour:

| key | action |
|---|---|
| `↑↓` / `jk` | move task selection |
| `PgUp`/`PgDn`, `g`/`G` | page, top/bottom |
| `←→` / `[` `]` / `1` `2` | switch detail tab |
| `/` | filter |
| `enter` / `r` | run the task |
| `d`, `v`, `tab`, `?` | benchmark, harbor view, jobs, help |
| `f` | **focus the detail pane** |

**Detail focus** — the pane border turns aqua:

| key | action |
|---|---|
| `esc` / `f` | back to list focus |
| `↑↓` / `jk` | scroll one line (describe) · change file (files) |
| `PgUp`/`PgDn` | scroll content ±15 |
| `g` / `G` | top / bottom of content |
| `←→` / `[` `]` / `1` `2` | switch detail tab (still) |
| `^d` / `^u` | scroll ±10, kept as an alias for muscle memory |

Changing the selected task or the detail tab resets `detail_scroll`;
changing the selected file resets `file_scroll`.

The fullscreen file overlay moves from `f` to `F`. It is unchanged
otherwise and stays worth keeping for reading one long file on the whole
terminal.

### 3. `ui.rs` — the three visible changes

**A new color.** `pub const BRIGHT: Color = Color::Rgb(0xf0, 0xf0, 0xf0)`,
brighter than the existing `WHITE` (`#e4e4e4`) and far brighter than the
`DIM` that `instruction.md` uses today.

**Task list rows** become three lines and a blank separator:

```
  2 EASY  python-115                5m
     def max_fill(grid, capacity) — fix the
     function so all test cases pass

  3 EASY  python-42                 5m
     def incr_list(l: list) — fix the function
     so all test cases pass
```

Line 1 is today's row (rank, difficulty badge, name, expert time).
Lines 2–3 are `summary` wrapped to the pane width and truncated to two
lines, with an ellipsis when it overflows. The `ALL TASKS` row stays one
line. A `ListItem` holding several `Line`s gives variable-height rows for
free; `ListState` selection and the highlight bar cover the whole item.

**Describe tab, reordered** — the metadata block moves to the bottom:

```
  python-115                             ← name, aqua bold

  <description, wrapped, BRIGHT>

  ── instruction.md ──────────────
  <instruction, wrapped, BRIGHT>

  ── details ─────────────────────
  complexity   #2 of 164 EASY
  category     debugging
  tags         debugging, humanevalfix, code-fixing
  est. time    expert 5m  junior 2h00m
  resources    1 cpu, 2048 MB ram, internet ?

  press <enter> to run this task
```

Wrapping stays pre-computed at the pane width (not `Wrap`) so the scroll
clamp remains exact. Lines that look like code — leading whitespace, or a
`def`/`class`/`import`/`assert` opener — are emitted verbatim rather than
wrapped, so `humanevalfix`'s embedded Python keeps its shape.

**Files tab** splits the detail area inside one border: the file list on
the left, carrying `Borders::RIGHT` as the divider, and the
syntax-highlighted body on the right. Highlighting reuses
`highlight::highlight`, which already covers Python, shell, Dockerfile,
TOML and YAML and caches per file. The pane's bottom title carries the
selected path, the scroll position and the key hints.

The tab strip in the pane title and the focus-colored border are the only
chrome; no nested boxes.

## Testing

New unit tests, all pure and offline:

- `derive_summary`: description wins; signature-leads for the
  `humanevalfix` instruction shape; prose fallback; empty input.
- `parse_memory_mb`: `memory_mb` integer, `'2G'`, `'512M'`, bare number,
  absent.
- listing order puts `instruction.md` then `task.toml` first.
- `wrap_text` / the two-line truncation helper.
- `app.rs` key routing (it has no tests today): `f` enters and `esc`
  leaves detail focus; `↑↓` moves the task selection under list focus and
  the file selection under detail focus on the files tab; changing task
  or tab resets the scroll.

Verification before the work is called done: `cargo test`, `cargo clippy
--release -- -D warnings` (CI treats warnings as errors), `python -m
unittest test_tbrun`, and a real `./tbrun.py start` against both
`humanevalfix` and `terminal-bench/terminal-bench-2-1`.

## Out of scope

- `tbrun.py` and its CLI. Task browsing lives entirely in the TUI.
- The jobs view, the run wizard, and the dataset picker.
- Any benchmark other than the two named, beyond the fact that
  `derive_summary` and `parse_memory_mb` are written to be generic rather
  than special-cased per dataset.
