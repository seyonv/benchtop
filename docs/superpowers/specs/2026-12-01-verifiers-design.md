# benchtop for Prime Intellect verifiers: explore, run, read

Date: 2026-12-01. Status: Part A approved to build; Part B deferred.

## Why

benchtop (`tbrun`) makes Harbor benchmarks browsable and runnable from the
terminal and says plainly what is being run. The owner wants the same for
Prime Intellect's `verifiers` environments, for one reason: to become fluent in
that toolchain. That means knowing what environments exist, reading how they are
built, running them, reading what came back, and later building one and
training on it with prime-rl.

So the tool is judged as a teaching instrument. Every screen should leave the
reader knowing a real name they could type themselves: the class, the file, the
flag, the command.

## Build order (owner's decision, 2026-12-01)

The owner does not want to pay for Prime Intellect now. So this design is
built in two parts, and only Part A is planned and built first.

**Part A: viewing. No Prime login, no payment, no model calls.**

- The hub list for all 1,968 environments, both generations.
- Pull, the anatomy header, the README, the file reader and the command tab.
  All of this is `prime env list|info|pull` plus a static scan, which were
  checked working without a login.
- The task list and task tab for current-API environments. This is free, but
  it installs the environment and runs its code locally, so it sits behind the
  consent step.
- Commands: `vf hub`, `vf pull`, `vf anatomy`, `vf install`, `vf tasks`.

Part A never asks for a login and never shows a Prime Inference option. Where
a run would start, the UI shows the exact `vf-run` command a person could type
and says running arrives in Part B.

**Part B: running and reading runs. Deferred until the owner asks.**

- Harness, model, endpoint and runtime pickers, the banner, `vf run`,
  `vf episodes`, `vf episode`, the report and the episode view.
- It will use an endpoint the owner already pays for or a local model, on the
  local `docker` or `subprocess` runtime. Prime Inference and Prime sandboxes
  stay optional and off by default.
- Everything marked UNVERIFIED below belongs to Part B and is settled by its
  first real run.

Sections below describe both parts; each Part B item is labelled.

## Facts this design rests on

Checked on 2026-12-01 against `verifiers` 0.4.1 and `prime` 0.29.0 installed in
a scratch folder. Items marked UNVERIFIED were read in source but not exercised.

1. **The hub has two generations of environment.** 1,968 environments in total.
   159 carry the tag `v1` and use the current API (`import verifiers.v1 as vf`,
   a package exporting a `Taskset` subclass through `__all__`). The rest use the
   old API (`load_environment()`, `verifiers>=0.1.x`). The current package is
   v1 only, so an old environment cannot load next to a new one. Every
   environment therefore needs its own isolated install.
2. **v1 vocabulary maps onto benchtop's.**

   | benchtop today | verifiers v1 | where it lives |
   |---|---|---|
   | dataset | taskset | `--env.taskset.id`, or the first bare argument |
   | harness | harness | 16 built in: `bash`, `terminus-2`, `claude-code`, `codex`, `mini-swe-agent`, `null`, ... (`loaders.builtin_harness_ids()`) |
   | model | model | `-m`, default `deepseek/deepseek-v4-flash` |
   | Docker | runtime | `docker`, `subprocess`, `prime` (hosted sandbox), `custom` |
   | (none) | env | wiring of an episode: `single_agent`, `best_of_n`, `best_of_n_judge`, `agentic_judge`, `user_sim` |
   | `result.json` | `traces.jsonl` | one line per episode under `<output-dir>/<run dir>/`, with `configs/` beside it |

3. **Commands.** `vf-run` runs. `vf-run --dry-run` resolves and writes the
   config and exits. `vf-debug` sets a task up and runs one command in it.
   `vf-validate` checks an environment. `prime env list|info|inspect|pull`
   reads the hub and works without login. `prime env list --output json`
   returns `{environments:[{environment, description, version, stars,
   updated_at, tags}], total, page, per_page}`.
4. **`prime env pull OWNER/NAME -t DIR`** extracts the package source,
   `pyproject.toml`, `README.md` and `.prime/.env-metadata.json`. Nothing is
   executed.
5. **A v1 environment in source** is a `vf.Taskset` subclass with `load()`
   returning tasks; a `vf.Task` subclass with methods decorated `@vf.reward`,
   `@vf.metric`, optional `toolsets()` and `validate()`; and config classes.
6. **A saved episode** (`Episode`) holds `id`, `env`, `task`, `ok`,
   `is_timeout`, `errors`, and `traces`. Each `Trace` holds `task`, `agent`
   (harness config and runtime), `tools`, `nodes` (the message graph), `calls`
   (one per model call, with usage and timing), `rewards` (name to score and
   weight), `metrics`, `stop_condition`, `ok`, and a `Timing` split into boot,
   setup, agent (model time against harness time), finalize and scoring.
7. **Model access.** The default endpoint is Prime Inference
   (`https://api.pinference.ai/api/v1`, key in `PRIME_API_KEY`, or the Prime
   CLI login). Any OpenAI-compatible endpoint can be used by setting a base URL
   and the name of the env var that holds its key. UNVERIFIED: the exact flag
   spelling on `vf-run`, and whether a local Ollama endpoint works unchanged.
8. **Not logged in.** This Mac has no Prime login today.
9. **UNVERIFIED: a real run.** No `vf-run` has been executed here, so the run
   directory name, the exact `traces.jsonl` content and the shape of
   `MessageNode` have not been seen on disk.

## Goals

1. Browse all hub environments from the terminal: search, filter by tag, sort
   by stars, see which generation each one is.
2. Read any environment without installing it: README, file list, source with
   syntax highlighting, and an "anatomy" header naming its taskset class, task
   class, reward functions and metrics with file and line.
3. For v1 environments: list the tasks, read one task's prompt and data.
4. For v1 environments: pick harness, model, endpoint and runtime; see a
   banner that says what each one is; see the exact `vf-run` command; run it.
5. Read a finished or running v1 run: score summary by reward function, then
   any episode turn by turn.

## Non-goals (this design)

- Running or listing tasks for old-API environments. They are browsable and
  readable; the tasks and run panes say "old API: read-only for now". Next
  design.
- `vf-debug` shell-in-a-task, scaffolding a new environment, `vf-validate`,
  `prime train`, hosted `prime eval run --hosted`. Later designs, in that order.
- Pushing anything to the hub. benchtop never writes to a Prime account.

## Anti-goals

- **Hiding the real tool.** If the reader finishes a session unable to type the
  `prime` or `vf-run` command themselves, the tool failed. Every action shows
  the command it ran.
- **A second tool.** Harbor and verifiers live in one UI with one jobs list.
- **Silently running strangers' code.** Reading source is safe. Installing an
  environment and loading its tasks runs its Python on this Mac. That step is
  always announced and confirmed once per environment.
- **Breaking Harbor.** Every existing test passes unchanged.

## Constraints

- `tbrun.py` stays standard-library only. It never imports `verifiers`.
- The Rust UI never parses verifiers formats. It reads JSON that the Python
  side prints, as it already does for `tbrun report` and `tbrun native`.
- Needs `uv` (already required for Harbor) and the `prime` CLI
  (`uv tool install prime`). Missing tools are reported in pre-flight.

## Approaches considered

1. **Verifiers side inside benchtop, Python does the talking (chosen).**
   `tbrun vf ...` subcommands shell out to `prime`, `uv` and `vf-run` and print
   JSON; the Rust UI gains a source switch and one new view. Reuses the task
   browser, file reader, pickers, banner and jobs list. Taskset rows only exist
   after Python code loads them, so something in Python has to do it anyway.
2. **Rust reads everything itself.** Works for hub listing and pulled source,
   fails for tasks (they are produced by running `Taskset.load()`), and would
   duplicate trace parsing that changes between verifiers versions. Dropped.
3. **A separate verifiers tool.** Duplicates the browser, pickers and jobs
   view, and splits the "what is actually running" idea in two. Dropped.

## Design

### Layout on disk

```
~/.cache/benchtop/vf/
  hub/page-<query-hash>.json          hub listings, 1 hour freshness
  envs/<owner>__<name>@<version>/
    src/                              `prime env pull` output (safe to read)
    venv/                             made by uv on first install
    anatomy.json                      from static source scan
    tasks.json                        from the probe, after install
<repo>/jobs/vf/<YYYY-MM-DD__HH-MM-SS>/   one verifiers run
<repo>/jobs/.logs/<name>.log             its live log, as for Harbor
```

### Python: `tbvf.py`, a sibling of `tbrun.py`

Standard library only. `tbrun.py` adds the folder of its real path to
`sys.path` (it is usually run through a symlink) and registers one subcommand
group, `tbrun vf`:

| command | does | runs third-party code? |
|---|---|---|
| `vf hub [--search S] [--tag T] [--sort stars] [--page N] --json` | wraps `prime --plain env list --output json`, adds `generation: "v1" \| "legacy"` from the `v1` tag, caches | no |
| `vf pull ENV` | `prime env pull` into `src/`; then confirms generation from `pyproject.toml` (`verifiers` requirement below 0.3 means legacy) | no |
| `vf anatomy ENV --json` | static scan of `src/` with `ast`: classes whose bases end in `Taskset`, `Task`, `TaskData`, `TasksetConfig`, `Harness`, `Env`; methods decorated `reward`, `metric`, `stop`; `__all__`; each with file and line. For legacy: the `load_environment` function, the env class it returns if it is a literal call, and functions passed to a `Rubric`. | no |
| `vf install ENV` | `uv venv` then `uv pip install -e src/` into `venv/` | **yes** |
| `vf tasks ENV --json [--limit 200]` | runs `vf_probe.py` with the env's own Python; caches to `tasks.json` | **yes** |
| `vf harnesses ENV --json` | probe: `builtin_harness_ids()` plus the taskset's default | yes (verifiers only) |
| `vf run ENV -a HARNESS -m MODEL [-n N] [-r R] [--runtime T] [--base-url U --key-var V] [-- passthrough]` | prints the banner, prints the exact `vf-run` command, runs it from the env's venv with `-o jobs/vf/<name>` | **yes** |
| `vf argv ...` | same arguments, prints the argv as JSON and exits (for the UI, as `tbrun native --print-source` is today) | no |
| `vf episodes RUN --json` | one row per episode: id, task key, ok, total reward, per-reward scores, turns, tokens, stop condition, seconds | no |
| `vf episode RUN ID --json` | one episode flattened to a list of turns | no |

`tbrun report` gains one branch: a run directory containing `traces.jsonl`
gets the verifiers report.

**`vf_probe.py`** is the only file that imports `verifiers`. It runs inside an
environment's venv and prints JSON. For `tasks` it resolves the taskset class
the same way `vf-run` does, calls `load()`, and emits per task: `key`, a
one-line summary (first 120 characters of the first user-visible prompt), the
full prompt, and the task data as a dict with long strings cut at 4,000
characters. It stops at `--limit`.

**Reading traces without verifiers.** `vf episodes` and `vf episode` parse
`traces.jsonl` as plain JSON with the standard library, so a run stays readable
even if its venv is deleted. Total reward is the weighted sum
`sum(score * weight)` over `rewards`, skipping nulls, shown beside any total
verifiers records itself; if they disagree, both are printed with a note, in
the spirit of the existing Harbor mean check. Flattening the message graph into
turns is left to the builder once a real file is on disk (fact 9); the output
contract is fixed:

```json
{"id": "...", "task_key": "...", "ok": true, "stop_condition": "...",
 "rewards": [{"name": "solved", "score": 1.0, "weight": 1.0}],
 "metrics": {"checks": 0.8},
 "timing": {"boot": 1.2, "setup": 0.4, "model": 9.1, "harness": 2.0, "scoring": 0.3},
 "errors": [],
 "turns": [{"role": "system|user|assistant|tool", "text": "...",
            "tool_calls": [{"name": "...", "arguments": "..."}],
            "tokens_in": 0, "tokens_out": 0, "seconds": 0.0}]}
```

### The banner (Part B)

```
  SOURCE   verifiers 0.4.1 (v1 API)
  TASKSET  primeintellect/general-agent@0.1.0   class GeneralAgentSolverTaskset
           2 of 140 tasks, 1 rollout each
  ENV      single-agent   one agent, one attempt per task
  HARNESS  bash           the loop and tools. No brain.
  MODEL    deepseek/deepseek-v4-flash
  ENDPOINT Prime Inference (PRIME_API_KEY: found via prime login)
  RUNTIME  docker         each task in its own container on this Mac
  SCORING  solved (weight 1.0)   metric: checks

  $ ~/.cache/benchtop/vf/envs/primeintellect__general-agent@0.1.0/venv/bin/vf-run \
      general-agent --env.agent.harness.id bash -m deepseek/deepseek-v4-flash -n 2 \
      -o jobs/vf/2026-12-01__15-20-11
```

Each line's gloss comes from a small table in `tbvf.py` (harness, env and
runtime ids to one-line plain descriptions), with "built-in" as the fallback,
as `KNOWN_AGENTS` does today. Pre-flight checks that fail the run before it
starts: `prime` and `uv` on PATH; the key variable set (or a Prime login when
the endpoint is Prime Inference); Docker reachable when the runtime is
`docker`; the `null` harness chosen with a model, or a real harness with none.

### The UI

A source switch, key `s`, shown in the title bar: `HARBOR | VERIFIERS`. The
Harbor side is untouched. On the verifiers side the same two views exist, plus
one new one.

**Environments (replaces the benchmark picker, key `d`):**

```
 VERIFIERS · hub · 1,968 environments · sort: stars · filter: v1
 ┌──────────────────────────────────────────────────────────────────────────┐
 │ ★30 zapier/AutomationBench            v1.0.7  legacy   tool-use eval      │
 │     Realistic multi-step business workflows across 47 simulated tools     │
 │▸★19 primeintellect/general-agent      v0.1.0  v1       pulled · installed │
 │     Self-growing tool-use tasks scored by DB-hash + verify(db)            │
 └──────────────────────────────────────────────────────────────────────────┘
  / search   t tag   o sort   g v1 only   enter open   s harbor
```

**Environment (the task view, reused):** left pane lists tasks (v1, after
install) or shows the install prompt; right pane has four tabs instead of two:

- `1 anatomy`: the header below, then the README.
- `2 task`: the selected task's prompt and data.
- `3 files`: the existing file list and highlighted reader, over `src/`.
- `4 command`: the commands for this environment a person could type
  (`prime env info`, `prime env pull`, `vf-run ... --dry-run`).

```
 ANATOMY  primeintellect/general-agent@0.1.0   v1 API   needs verifiers[harbor]>=0.3.1
   taskset  GeneralAgentSolverTaskset     general_agent/taskset.py:116
   task     GeneralAgentTask              general_agent/taskset.py:49
   reward   solved  (weight 1.0)          general_agent/taskset.py:85
   metric   checks                        general_agent/taskset.py:54
   tools    toolsets()                    general_agent/taskset.py:51
   env      single-agent (default)        harness: bash (default)
```

`enter` on an anatomy row opens that file at that line in the full-screen
reader. This is the "inner workings" feature and it needs no install.

Opening an environment that is not pulled pulls it (safe, automatic). Tasks
and running need an install, which shows once:

```
  Installing runs this environment's Python code on this Mac.
  You can read all of it first in the files tab.   [i] install   [esc] not now
```

**Run flow (Part B):** `enter` on a task or on "all tasks" opens the existing chain of
pickers with two added steps: harness, model, endpoint (Prime Inference, or a
saved OpenAI-compatible endpoint; each marked reachable or not, as the model
picker does today), runtime, then the banner as the confirm screen.

**Jobs view (Part B):** one list for both sources, with a source column. Selecting a
verifiers run shows the report; `enter` opens the new episode view.

**Episode view (new, Part B):**

```
 RUN 2026-12-01__15-20-11 · general-agent · bash · deepseek-v4-flash · mean 0.50
 ┌ episodes ───────────────┐┌ episode 2 · task refund-ledger · reward 0.0 ──────┐
 │  1 ✓ 1.00  12 turns  41s ││ rewards   solved 0.0 ×1.0     metric checks 0.40  │
 │▸ 2 ✗ 0.00  30 turns 118s ││ stopped   max_turns     time: model 96s tools 14s │
 │                          ││ ───────────────────────────────────────────────── │
 │                          ││ SYSTEM    You are an agent with tools ...         │
 │                          ││ USER      Reconcile the refund ledger so that ... │
 │                          ││ ASSISTANT I'll list the tables first.             │
 │                          ││   → call  query_db {"sql": "select ..."}          │
 │                          ││ TOOL      3 rows: ...                             │
 └──────────────────────────┘└───────────────────────────────────────────────────┘
  ↑↓ episode   f focus transcript   n/p next/prev turn   e errors   r raw json
```

While a run is in progress the list refreshes as lines are appended to
`traces.jsonl`.

### The report (`tbrun report` on a verifiers run) (Part B)

Episodes finished and failed; mean total reward; a row per reward function
(mean, weight, how many scored null); a row per metric; stop conditions
counted; errors grouped by type; tokens in and out; seconds split into boot,
setup, model, harness, scoring. Then one line saying where the number came
from: which taskset, harness, model, and how many of the tasks were run.

## Decisions added after the builder review

These are the author's calls, not things the owner asked for. Each can be
overruled in review.

1. **What counts as the run directory.** `vf-run` writes to
   `output_dir / run.dir`, and `run.dir` defaults to the run's own name. benchtop
   passes `-o jobs/vf` and sets the run directory name to its timestamp, so the
   run is `jobs/vf/<timestamp>/` with `traces.jsonl` directly inside. UNVERIFIED
   flag spelling (`--run.dir`); if it cannot be set, the jobs scan instead
   treats any folder under `jobs/vf/` that contains `traces.jsonl` as a run.
2. **Running one task.** `vf-run` selects tasks with `--select.*`
   (`configs/select.py`): `idx` (positions and slices such as `0:10,17`),
   `ids`, `keys`, `names`. `enter` on a task runs `--select.keys <task key>`;
   "all tasks" passes no selection; `-n N` stays as "first N". The probe emits
   each task's `key` and `idx` so this works.
3. **The model list.** With a Prime login, the picker is filled live from
   `prime --plain inference models --output json` (`.data[].id`, with pricing
   when present), searchable with `/`. Without a login it shows the one known
   default (`deepseek/deepseek-v4-flash`) marked "needs `prime login`", plus
   free text. For any other endpoint the model is typed in.
4. **Saved endpoints.** `~/.config/benchtop/endpoints.json`, a list of
   `{name, base_url, key_var}`. Prime Inference is built in and not stored.
   Added with `tbrun vf endpoint add NAME --base-url U --key-var V`, removed
   with `tbrun vf endpoint rm NAME`; the UI's endpoint picker has an "add"
   row that asks the same three things. Only the variable's name is stored,
   never a key. An endpoint is "reachable" when its variable is set.
5. **Harness credentials.** On the verifiers side every harness's model calls
   go through the chosen endpoint. The Harbor side's subscription-login rules
   for `claude-code` and `codex` do not carry over. UNVERIFIED for those two
   harnesses; the real run settles it, and if they need their own login the
   picker marks them "not supported yet" in this slice.
6. **Env wiring.** No env picker in this slice. The taskset's own default is
   used and named in the banner. Episodes can still hold several traces (a
   judge env produces more than one), so the `vf episode` contract is
   `{id, task_key, ok, errors, traces: [...]}` where each trace has the
   `agent` name, `rewards`, `metrics`, `timing`, `stop_condition` and `turns`
   shown in the example above. The episode's total reward is the first
   trainable agent's weighted sum. The view shows that trace and lists the
   others under key `a`; the report gives reward rows per agent name when
   there is more than one.
7. **Consent.** Per version, since a new version is new code. The record is an
   empty file `consented` in `envs/<owner>__<name>@<version>/`. `vf install`,
   `vf tasks`, `vf harnesses` and `vf run` all check it. From the shell they
   print the same warning and ask `[y/N]`; `-y` answers yes and writes the
   record. `vf tasks`, `vf harnesses` and `vf run` install first if needed,
   after consent. In the UI the harness picker opens only for an installed
   environment, which running requires anyway.

## Error handling

- `prime` missing, hub unreachable: the environments list shows the cached
  page with its age, or the install hint.
- Pull, install or probe fails: the command, its exit code and the last 30
  lines of output are shown in the pane; nothing is cached.
- A taskset whose `load()` needs network or secrets: the probe's error is
  shown as is; source and anatomy still work.
- Run exits non-zero: the jobs row is marked failed and `l` opens its log, as
  for Harbor.

## Testing

- Python (`test_tbvf.py`, pytest, no network): hub JSON to rows with
  generation; anatomy over two small fixture packages (one v1, one legacy)
  checked in under `testdata/vf/`; argv building for every picker combination;
  pre-flight outcomes; trace summarising and turn flattening over a fixture
  `traces.jsonl` captured from one real run and trimmed.
- Rust: parsing each JSON contract above; the source switch leaves Harbor
  state untouched; episode view navigation, using the existing headless app
  test pattern.
- One manual end-to-end pass recorded in the plan: browse, open, read anatomy,
  install, list tasks, run two tasks, read both episodes.

## Left to the builder

- Whether `tbvf.py` commands are functions in one file or a small package.
- Turn flattening for branched message graphs (show the main branch; note when
  others exist).
- Cache freshness times and the hub page size.
- Exact key bindings where the ones sketched collide with existing ones.

## Open point for the owner

None for Part A. Part B needs a model endpoint that is not Prime-billed; that
is asked when Part B starts.
