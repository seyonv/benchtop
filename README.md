# benchtop

**htop for agent benchmarks.** Browse a benchmark, read the tasks, pick a
harness and a model, run it, and read the score — without leaving the terminal.

![the benchtop UI](docs/media/hero.gif)

benchtop drives [Harbor](https://github.com/laude-institute/harbor), which can
run Terminal-Bench, SWE-bench, HumanEvalFix and a few dozen others, and browses
Prime Intellect's [verifiers](https://github.com/PrimeIntellect-ai/verifiers)
environments. The project is `benchtop`; the command you type is `tbrun`.

## Why this exists

`harbor run` takes three independent things:

```
-d {dataset}   which tasks
-a {agent}     the HARNESS — the loop, tools and prompts. No brain.
-m {model}     the LLM the harness calls
```

It tells you almost nothing about what it picked. Leave out `-a` and you
silently get `oracle`, which runs each task's own reference solution and never
touches a model — a useful run, since it proves your Docker setup works against
the benchmark, but it measures no agent at all. People have published `oracle`
numbers as agent scores.

`tbrun` says who is actually running before it starts, streams harbor's own
output untouched, and decodes `result.json` into something you can read:

![the pre-flight banner](docs/media/preflight.png)

Nothing is hidden and nothing is wrapped. The exact `harbor run` command is
printed before it executes, so you can always copy it and drop benchtop.

## Install

```bash
git clone https://github.com/seyonv/benchtop
cd benchtop
uv tool install harbor        # the benchmark runner tbrun drives
./tbrun.py agents             # should print the harness list
```

You need **Docker running** (every task executes in a container) and
**Python 3.10+**. tbrun itself has no third-party dependencies — it is one
stdlib-only file.

The full-screen UI is a separate Rust binary that builds itself the first time
you run `./tbrun.py start` (~15s, needs [rustup](https://rustup.rs)). Everything
else works without it.

Optionally put it on your PATH:

```bash
ln -s "$PWD/tbrun.py" ~/.local/bin/tbrun
```

## Your first run, in 30 seconds

```bash
./tbrun.py run -a oracle -l 3
```

`oracle` runs each task's reference solution, so this needs **no API key and
costs nothing**. It downloads the benchmark, builds three containers, and should
score 1.0 on all three. If it does, your Docker setup is good and every real run
below will work.

Then point a real harness at a real model:

```bash
export ANTHROPIC_API_KEY=...
./tbrun.py run -a terminus-2 -m claude-sonnet-5 -n 4
```

Flags tbrun doesn't recognise are passed straight through to harbor, so
`-l 10` (limit), `-i 'polyglot_python*'` (include) and the rest work as usual.

## The full-screen UI

```bash
./tbrun.py start
```

| key | does |
|---|---|
| `↑` `↓` | move through the task list, easiest first |
| `←` `→` / `1` `2` | describe / files for the selected task |
| `f` | focus the detail pane — then `↑` `↓` read it, `esc` gives them back |
| `F` | read the selected file full screen |
| `/` | filter tasks by name |
| `enter` | pick a harness → pick a model → confirm → run |
| `d` | switch to another benchmark |
| `tab` | jobs view |
| `?` | help |
| `esc` `q` | quit |

The task list carries a wrapped description under every name, so a benchmark
whose task ids are `python-0` … `python-163` is still browsable — the column
falls back to the function signature in `instruction.md` when the manifest
ships no description of its own. The **files** tab lists every file in the
task, syntax highlighted, `↑` `↓` to move between them.

The model picker checks your credentials first and marks each model with
whether you can actually call it — API key, subscription login (`claude
setup-token`, `codex login`), or a local Ollama model — so you find out before
a container gets built rather than after.

The jobs view lists every run you have done with its score, and shows the same
decoded report alongside:

![the jobs view](docs/media/jobs.gif)

## Verifiers environments

`tbrun start --source verifiers` (or `s` in the UI to switch source) browses the
Prime Intellect environments hub, shows how an environment is built, and lists
its tasks. Everything the UI does is a `tbrun vf` command, and the command tab
lists each one it ran. Run on its own, a `tbrun vf` command prints every external
command (`prime`, `uv`) as it runs it.

The one extra requirement is `uv tool install prime`. Browsing needs no Prime
account: nothing here logs in or calls a model.

| command | does |
|---|---|
| `tbrun vf hub` | browse the environments hub (`--search`, `--tag`, `--sort`, `--page`, `--json`) |
| `tbrun vf pull owner/name[@version]` | download an environment |
| `tbrun vf anatomy owner/name[@version]` | show how an environment is built |
| `tbrun vf install owner/name[@version]` | install an environment's dependencies |
| `tbrun vf tasks owner/name[@version]` | list an environment's tasks (`--limit`, `--refresh`, `--json`) |

Keys on the verifiers side:

| key | does |
|---|---|
| `d` | browse the hub |
| `/` `o` `g` | in the hub: search, change the sort, v1 environments only |
| `enter` | in the hub: open the selected environment |
| `1`-`4` | anatomy / task / files / command |
| `f` then `enter` | open an anatomy row's file at its line |
| `i` | list the tasks (asks before installing) |
| `s` | switch source back to Harbor |
| `?` | help |
| `esc` | close the hub |
| `q` `esc` | quit (outside the hub) |

Listing tasks installs the environment into its own folder under `~/.cache/benchtop/vf/` and runs its code; benchtop asks first, once per version. Pass `-y` to `vf install` or `vf tasks` to skip the question.

Running environments is not built yet.

## Reading a result

```bash
./tbrun.py report                    # newest run in jobs/
./tbrun.py report jobs/2026-08-31__13-50-24
```

![a decoded report](docs/media/report.png)

A partial run is the thing benchmark tooling most often reports dishonestly.
tbrun always shows the denominator: `mean 0.8125 = 13/16` on a 89-task
benchmark, with `never ran 73 of 89` stated plainly. A mean over 16 of 89 tasks
is not a Terminal-Bench score, and the report will not let you forget it.

Runs land in `jobs/` next to `tbrun.py`. Use `-o somewhere/else` to put them
anywhere.

## Which harness am I running?

This is the distinction the whole tool is built around. The harness is the loop,
the tools and the prompts. The model is the brain. They are scored together, and
swapping either one changes the number.

![tbrun agents](docs/media/agents.png)

Your own harness is an import path, which is the point at which benchtop stops
being a viewer and starts being useful:

```bash
./tbrun.py run -a my_harness.adapter:MyAgent -m claude-sonnet-5
```

## The benchmarks

Seventeen are offered by name. Any other Harbor dataset works too — type its name
in the UI or pass `-d`. Browse the rest at
[hub.harborframework.com/datasets](https://hub.harborframework.com/datasets).

| benchmark | tasks | what it measures |
|---|--:|---|
| `terminal-bench/terminal-bench-2-1` | 89 | general terminal work — compile, debug, configure, exploit. The default. |
| `terminal-bench/terminal-bench@4.0.0` | 66 | Terminal-Bench 4 — a wholly new task set, no task shared with 2.1. Pinned, because the bare name follows whatever the registry tags `latest`. |
| `terminal-bench/terminal-bench@3.0.0` | 74 | Terminal-Bench 3 — the set 4.0 was cut down from; it keeps the 8 tasks 4.0 dropped. |
| `humanevalfix` | 164 | repair a subtly broken Python function until `check()` passes. Tiny containers, the cheapest real signal there is. |
| `gso` | 102 | make real Python repos faster — llama-cpp-python, HF datasets. Scored on measured speedup, so refactoring gets a number. |
| `algotune` | 154 | rewrite a reference algorithm to run faster. Speedup-scored, like gso but self-contained. |
| `gabeorlanski/slopcodebench` | 36 | implement a spec, then extend your own code as it changes. Measures structural erosion across checkpoints. |
| `featurebench-lite` | 30 | implement a feature in a real Python repo (astropy, transformers). Small enough to run whole. |
| `bigcodebench-hard-complete` | 145 | hard Python function writing against real libraries, reward-verified. |
| `evoeval` | 100 | HumanEval mutated until it is genuinely hard. Pure Python authoring. |
| `swesmith` | 100 | synthetic multi-file Python breakages. SWE-bench shaped, much cheaper. |
| `quixbugs` | 80 | one-line defect repair. 40 Python, 40 Java — filter with `-i 'quixbugs-python-*'`. |
| `aider-polyglot` | 225 | Exercism-style editing across languages. 34 Python — filter with `-i 'polyglot_python*'`. |
| `swtbench-verified` | 433 | SWE-bench inverted: write the tests that reproduce the issue. |
| `swebench_multilingual` | 300 | SWE-bench beyond Python — Java, Go, Rust, JS. Same shape, different ecosystems. |
| `swebenchpro` | 731 | SWE-bench Pro — longer, multi-file, multi-language issues chosen to be harder than Verified. |
| `swebench-verified` | 500 | the canonical Python repo bug-fix set — django, sympy, sphinx. Its images are amd64; on Apple silicon see below. Expensive; cap it with `-l`. |

Task counts are a hint for sizing a benchmark you have not downloaded yet; once
it is cached the real count is scanned from disk.

Harbor caches tasks under the publishing org, so the three `terminal-bench/*`
versions share one cache directory — the ready count shown against them is the
union of everything downloaded from that org, not that version's task list.

## Apple silicon

`swebench-verified` and friends ship amd64 images, which run under emulation on
an M-series Mac — slowly, and sometimes not at all.

```bash
./tbrun.py native swebench-verified --dry-run   # say what would change
./tbrun.py native swebench-verified             # build for this machine instead
./tbrun.py native swebench-verified --revert    # put the amd64 images back
```

`tbrun run` notices when a dataset has been retargeted and builds from the
edited task directory rather than harbor's copy.

## Auth

tbrun checks credentials before it builds anything:

| harness | accepts |
|---|---|
| any Anthropic model | `ANTHROPIC_API_KEY` |
| `claude-code` | also `CLAUDE_CODE_OAUTH_TOKEN` from `claude setup-token` — billed to your subscription, not per token |
| any OpenAI model | `OPENAI_API_KEY` |
| `codex` | also `~/.codex/auth.json` from `codex login` |
| any Gemini model | `GOOGLE_API_KEY` |
| local models | a running Ollama, listed automatically |

`mini-swe-agent` hands the model name to litellm inside the container untouched,
so it needs a provider prefix (`anthropic/claude-sonnet-5`). tbrun catches that
before the container is built, which is a much faster way to learn about the typo
than watching an install finish first.

## Tests

```bash
python3 -m unittest test_tbrun -v      # 115 tests, no dependencies
cargo build --release --manifest-path tbtui/Cargo.toml
```

## Licence

MIT.
