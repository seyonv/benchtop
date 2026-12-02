# Verifiers Viewing (Part A) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let `tbrun start` browse every Prime Intellect hub environment, open one, and read its anatomy, README, source and (for current-API environments) its tasks, with no Prime login, no payment and no model calls.

**Architecture:** A new standard-library module `tbvf.py` sits beside `tbrun.py` and backs a `tbrun vf` command group. It shells out to `prime` and `uv`, caches under `~/.cache/benchtop/vf/`, and prints JSON. A second small file, `vf_probe.py`, is the only code that imports `verifiers`; it runs inside an environment's own venv. The Rust UI gains a source switch and reads only that JSON, in a new module `vf.rs`.

**Tech Stack:** Python 3.11 standard library (`ast`, `tomllib`, `json`, `subprocess`, `argparse`), `unittest`; Rust with ratatui, serde_json (already a dependency), syntect; external tools `prime` (0.29.0) and `uv`.

**Spec:** `docs/superpowers/specs/2026-12-01-verifiers-design.md`. Only the items it labels Part A. Read "Build order", "Facts", "Anti-goals", "Constraints", the Part A rows of the command table, the Environments and Environment screens, and builder-review decisions 2 (probe emits `key` and `idx`) and 7 (consent).

## Global Constraints

- `tbrun.py` and `tbvf.py` import nothing outside the standard library and never import `verifiers`.
- The Rust UI never parses verifiers or hub formats directly; it runs `python3 <tbrun.py> vf ... --json` and parses that.
- Part A never requires `prime login`, never mentions Prime Inference as an action, and never calls a model.
- Every external command `tbvf` runs is built by a pure `*_argv()` function and is shown to the user somewhere (status line, command tab or stderr).
- `prime` is always called with `--plain`, and list calls with `--output json`.
- Third-party code runs only in `vf install` and `vf tasks`, and only after consent for that exact `owner/name@version`.
- Cache root: `~/.cache/benchtop/vf/`, overridable with env var `BENCHTOP_VF_CACHE` (tests rely on this).
- Every existing test in `test_tbrun.py` and every existing Rust test passes unchanged. Harbor behaviour does not change.
- Tests are `unittest` (`python3 -m unittest test_tbvf -v`), no network, no `prime`, no `uv`: subprocess calls are injected or mocked.
- Commit messages: plain, no tool or AI attribution of any kind.
- Work happens in `~/Desktop/repos/tbrun-benchtop` on a branch `verifiers-viewing`.

## Review Focus

1. `prime` or `uv` is not installed: every `vf` command exits 1 with one line naming the install command (`uv tool install prime`); the UI shows that line in the list pane and stays usable for Harbor. (Task 2)
2. The hub is unreachable or `prime` prints non-JSON: the cached page is returned with its age; with no cache, exit 1 with the first line of the error. (Task 2)
3. An environment whose source does not parse (syntax error, non-UTF-8 file, 5 MB data file): anatomy skips that file, records it under `skipped`, and still returns the rest. (Task 4)
4. A taskset whose `load()` raises, needs a secret, or never ends: the probe is cut off by `--limit` and a 120 second timeout; the error text is returned in JSON `error`, and nothing is written to `tasks.json`. (Task 5)
5. The UI is waiting on a pull, install or probe: it never blocks key handling; the work runs on a thread and `q` still quits. (Tasks 7, 8)

---

## File structure

| file | responsibility |
|---|---|
| `tbvf.py` (new) | ids and cache paths, hub listing, pull, generation, anatomy scan, consent, install, tasks, `vf` argument parsing |
| `vf_probe.py` (new) | runs in an environment's venv; loads its taskset; prints tasks JSON |
| `test_tbvf.py` (new) | unit tests for `tbvf.py` |
| `testdata/vf/hub-page.json` (new) | a trimmed real `prime env list --output json` page (6 rows, 2 tagged `v1`) |
| `testdata/vf/v1env/` (new) | a 40-line v1-style package: `pyproject.toml`, `README.md`, `mini_env/__init__.py`, `mini_env/taskset.py` |
| `testdata/vf/legacyenv/` (new) | a 25-line old-API package: `pyproject.toml`, `legacy_env.py` |
| `tbrun.py` (modify) | register `vf` in `parse_args()`/`main()`; pass `--source` through in `cmd_start` |
| `tbtui/src/vf.rs` (new) | JSON shapes and the functions that call `tbrun vf` |
| `tbtui/src/app.rs` (modify) | `Source`, hub overlay, opening an environment, consent, tab set per source |
| `tbtui/src/ui.rs` (modify) | hub list, anatomy tab, task tab, command tab, consent overlay, header and footer text |
| `tbtui/src/main.rs` (modify) | `mod vf;` and a `--source` flag |
| `README.md` (modify) | a "Verifiers" section |
| `.github/workflows/ci.yml` (modify) | run `test_tbvf` as well |

---

### Task 1: ids, cache paths and the `vf` command group

**Files:** Create `tbvf.py`, `test_tbvf.py`. Modify `tbrun.py` (`parse_args`, `main`).

**Interfaces — produces:**

```python
@dataclass(frozen=True)
class EnvId:
    owner: str
    name: str
    version: str | None          # None = not pinned
    @property
    def slug(self) -> str         # "owner/name"
    def dirname(self, version: str) -> str   # "owner__name@version"

def parse_env_id(text: str) -> EnvId        # raises ValueError unless "owner/name[@version]"
def cache_root() -> Path                     # $BENCHTOP_VF_CACHE or ~/.cache/benchtop/vf
def env_dir(env: EnvId, version: str) -> Path   # cache_root()/"envs"/env.dirname(version)
def find_env_dir(env: EnvId) -> Path | None  # pinned: that dir if present; unpinned: newest by mtime among owner__name@*
def tool_check(names: tuple[str, ...] = ("prime", "uv")) -> str | None   # None, or one line: "prime is not on PATH (uv tool install prime)"
def main(argv: list[str]) -> int             # entry for `tbrun vf ...`
```

- [ ] **Step 1: Write failing tests** in `test_tbvf.py` (same header style as `test_tbrun.py`):

```python
class TestEnvId(unittest.TestCase):
    def test_parses_owner_name_and_version(self):
        e = tbvf.parse_env_id("primeintellect/general-agent@0.1.0")
        self.assertEqual((e.owner, e.name, e.version), ("primeintellect", "general-agent", "0.1.0"))
        self.assertEqual(e.slug, "primeintellect/general-agent")
        self.assertEqual(e.dirname("0.1.0"), "primeintellect__general-agent@0.1.0")
    def test_unpinned_has_no_version(self):
        self.assertIsNone(tbvf.parse_env_id("zapier/AutomationBench").version)
    def test_rejects_ids_that_could_escape_the_cache(self):
        for bad in ("general-agent", "a/b/c", "../x/y", "a/..", "a/b@../z", ""):
            with self.assertRaises(ValueError, msg=bad):
                tbvf.parse_env_id(bad)

class TestCache(unittest.TestCase):
    def test_cache_root_honours_override(self):
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": "/tmp/x"}):
            self.assertEqual(tbvf.cache_root(), Path("/tmp/x"))
    def test_find_env_dir_picks_newest_version_when_unpinned(self):   # make @0.1.0 then @0.2.0 in a tempdir
        ...assert name ends "@0.2.0"
    def test_tool_check_names_the_install_command(self):
        with mock.patch("shutil.which", return_value=None):
            self.assertIn("uv tool install prime", tbvf.tool_check(("prime",)))
```

Allowed characters for owner, name and version: `[A-Za-z0-9._-]+`, and none may equal `.` or `..`.

- [ ] **Step 2:** Run `python3 -m unittest test_tbvf -v`. Expected: import error.
- [ ] **Step 3: Implement** the interface. `main(argv)` builds an `argparse` parser `tbrun vf` with subparsers `hub`, `pull`, `anatomy`, `install`, `tasks`; each later task fills its own handler; for now each prints `not implemented` and returns 2.
- [ ] **Step 4: Wire into `tbrun.py`.** In `main()`, before `parse_args()`: if `sys.argv[1:2] == ["vf"]`, insert `str(Path(__file__).resolve().parent)` at `sys.path[0]`, `import tbvf`, and `return tbvf.main(sys.argv[2:])`. (The script is normally run through a symlink, so the resolved parent is required.) Add `vf` to the overview text in `render_overview()` as one line: `tbrun vf hub|pull|anatomy|install|tasks   Prime Intellect verifiers environments`.
- [ ] **Step 5:** Run both suites: `python3 -m unittest test_tbvf test_tbrun -v`. Expected: all pass. Run `./tbrun.py vf hub`; expected: `not implemented`, exit 2.
- [ ] **Step 6: Commit** `tbvf: env ids, cache paths and the vf command group`.

---

### Task 2: the hub listing

**Files:** Modify `tbvf.py`, `test_tbvf.py`. Create `testdata/vf/hub-page.json` (capture with `prime --plain env list -n 6 --sort stars --output json`, keep it verbatim; it must contain at least one row tagged `v1` — if the top six have none, append one row from `prime --plain env list -n 1 --tag v1 --output json` and fix `total`).

**Interfaces — produces:**

```python
def hub_argv(search: str | None, tag: str | None, sort: str, page: int, per_page: int = 50) -> list[str]
    # ["prime","--plain","env","list","--output","json","-n","50","-p","1","--sort","stars","--order","desc", ("-s",search)?, ("-t",tag)?]
    # order is "asc" when sort == "name", else "desc"
def hub_rows(payload: dict) -> dict
    # {"total": int, "page": int, "per_page": int,
    #  "environments": [{"id","description","version","stars","updated","tags","generation","pulled","installed"}]}
    # generation = "v1" if "v1" in tags else "legacy"
    # pulled = find_env_dir(...) has src/ ; installed = it has venv/
def hub(search, tag, sort, page, *, run=subprocess.run, now=time.time) -> tuple[dict, str | None]
    # returns (rows payload + {"cached_age_s": int | None}, error line or None)
```

JSON printed by `tbrun vf hub --json` is the first element of that tuple plus `"error"`.

Cache rule: file `cache_root()/"hub"/<sha1 of the argv joined by \0, first 16 hex>.json`. Fresh for 3,600 seconds: return it without calling `prime`. Otherwise call `prime` (timeout 30 s); on success write the cache; on failure (non-zero exit, timeout, or stdout that is not JSON) return the stale cache with its age and the error line, or an empty listing and the error line when there is no cache. `pulled`/`installed` are always recomputed, never cached.

- [ ] **Step 1: Failing tests:**

```python
class TestHub(unittest.TestCase):
    def test_argv_for_default_and_filtered_listing(self):
        self.assertEqual(tbvf.hub_argv(None, None, "stars", 1),
            ["prime","--plain","env","list","--output","json","-n","50","-p","1","--sort","stars","--order","desc"])
        self.assertEqual(tbvf.hub_argv("math", "v1", "name", 2)[-8:],
            ["--sort","name","--order","asc","-s","math","-t","v1"])
    def test_rows_carry_generation_from_the_v1_tag(self):
        rows = tbvf.hub_rows(json.loads(FIXTURE_HUB.read_text()))["environments"]
        self.assertEqual({r["generation"] for r in rows}, {"v1", "legacy"})
        self.assertTrue(all(r["id"].count("/") == 1 for r in rows))
    def test_fresh_cache_is_served_without_calling_prime(self): ...        # run mock asserts not called on 2nd call
    def test_stale_cache_is_returned_with_its_age_when_prime_fails(self): ...  # error line non-None, cached_age_s >= 3600
    def test_no_cache_and_no_prime_gives_empty_listing_and_an_error(self): ...
    def test_garbage_stdout_is_an_error_not_a_crash(self): ...              # stdout "<html>" -> error line set
    def test_rows_with_missing_tags_or_description_do_not_crash(self): ...   # row {"environment":"a/b"} -> tags [], description ""
```

- [ ] **Step 2:** run, expect failures. **Step 3:** implement; the `hub` handler takes `--search --tag --sort {stars,name,created_at,updated_at} --page --json`; without `--json` it prints a table (`★ stars  id  version  generation` then the description indented), preceded by the exact `prime` command on a `$` line. `tool_check(("prime",))` runs first.
- [ ] **Step 4:** run tests, expect pass. Then for real: `./tbrun.py vf hub --sort stars | head -12`; expected: a `$ prime --plain env list ...` line and rows.
- [ ] **Step 5: Commit** `tbvf: hub listing with a one-hour cache`.

---

### Task 3: pull and generation

**Files:** Modify `tbvf.py`, `test_tbvf.py`. Create `testdata/vf/v1env/` and `testdata/vf/legacyenv/`.

Fixture `v1env/pyproject.toml`: name `mini-env`, version `0.2.0`, `tags = ["v1"]`, `dependencies = ["verifiers>=0.3.1"]`. `v1env/mini_env/__init__.py`: `from mini_env.taskset import MiniTaskset` and `__all__ = ["MiniTaskset"]`. `v1env/mini_env/taskset.py`, with these exact shapes (bodies trivial):

```python
import verifiers.v1 as vf

class MiniData(vf.TaskData):
    answer: str = ""

class MiniTask(vf.Task[MiniData, vf.State, vf.TaskConfig]):
    @classmethod
    def toolsets(cls, config): return []
    @vf.metric
    async def length(self, trace): return 1.0
    @vf.reward(weight=0.75)
    async def correct(self, trace): return 1.0
    @vf.reward
    async def polite(self, trace): return 1.0

class MiniConfig(vf.TasksetConfig):
    pass

class MiniTaskset(vf.Taskset[MiniTask, MiniConfig]):
    def load(self):
        for i in range(3):
            yield MiniTask(MiniData(prompt=f"What is {i}+{i}?", answer=str(2*i), name=f"sum-{i}"), self.config.task)
```

Fixture `legacyenv/pyproject.toml`: name `legacy-env`, version `0.1.3`, `dependencies = ["verifiers>=0.1.2"]`. `legacyenv/legacy_env.py`:

```python
import verifiers as vf

def exact(completion, answer, **kwargs): return 1.0
def brevity(completion, **kwargs): return 0.5

def load_environment(split="train"):
    rubric = vf.Rubric(funcs=[exact, brevity], weights=[1.0, 0.2])
    return vf.SingleTurnEnv(dataset=None, rubric=rubric)
```

**Interfaces — produces:**

```python
def pull_argv(env: EnvId, target: Path) -> list[str]
    # ["prime","--plain","env","pull",env.slug,"-t",str(target)] + (["-v",env.version] if env.version else [])
def project_meta(src: Path) -> dict
    # {"name","version","description","tags":[...],"verifiers_req": str | None}   from src/pyproject.toml via tomllib; missing file -> all empty, version "unknown"
def generation(meta: dict) -> str
    # "v1" | "legacy". Rule, in order:
    #  1. verifiers_req has a lower bound (first match of r"(>=|==|~=|>)\s*(\d+)\.(\d+)"): (major, minor) >= (0, 3) -> "v1", else "legacy"
    #  2. "v1" in tags -> "v1"
    #  3. otherwise "legacy"
def pull(env: EnvId, *, run=subprocess.run) -> tuple[Path | None, str | None]
    # returns (env dir, error). Pulls into cache_root()/"envs"/".incoming-<pid>", reads project_meta()["version"],
    # then renames to env_dir(env, version)/"src". If that src/ already exists, the incoming copy is removed and the existing dir returned.
```

`verifiers_req` is the first entry of `[project].dependencies` whose name part (before any of `[<>=~! ;`) equals `verifiers`, case-insensitive.

- [ ] **Step 1: Failing tests:** argv with and without a pinned version; `project_meta` on both fixtures (`version` `0.2.0` / `0.1.3`, `verifiers_req` strings); `generation` for: `verifiers>=0.3.1` → v1, `verifiers[harbor]>=0.3.1` → v1, `verifiers>=0.1.2` → legacy, `verifiers==0.1.9` → legacy, `verifiers` with tags `["v1"]` → v1, `verifiers` with no tags → legacy, no dependency and no tags → legacy; `pull` with a fake `run` that copies `testdata/vf/v1env` into the `-t` target lands at `<cache>/envs/x__mini-env@0.2.0/src/pyproject.toml`; a second `pull` returns the same dir and leaves no `.incoming-*` behind; a `run` that exits 1 returns `(None, <last stderr line>)` and leaves no `.incoming-*`; malformed `pyproject.toml` gives version `unknown` and no exception.
- [ ] **Step 2:** run, fail. **Step 3:** implement; the `pull` handler prints the `$` command line, then `pulled <slug>@<version> -> <dir>` and `generation: v1|legacy (<verifiers_req>)`. No consent is involved: pulling executes nothing.
- [ ] **Step 4:** tests pass. For real: `./tbrun.py vf pull primeintellect/general-agent`; expected: a dir ending `primeintellect__general-agent@0.1.0` and `generation: v1`.
- [ ] **Step 5: Commit** `tbvf: pull an environment's source and tell which API it uses`.

---

### Task 4: anatomy

**Files:** Modify `tbvf.py`, `test_tbvf.py`.

**Interfaces — produces:**

```python
def anatomy(src: Path) -> dict
def write_anatomy(env_dir: Path) -> dict        # anatomy(env_dir/"src") saved to env_dir/"anatomy.json"
```

Output shape (this is the contract the UI parses):

```json
{"id_hint": "mini-env", "version": "0.2.0", "generation": "v1", "verifiers_req": "verifiers>=0.3.1",
 "exports": ["MiniTaskset"],
 "rows": [
   {"kind": "taskset", "name": "MiniTaskset", "detail": "",            "file": "mini_env/taskset.py", "line": 17},
   {"kind": "task",    "name": "MiniTask",    "detail": "",            "file": "mini_env/taskset.py", "line": 6},
   {"kind": "data",    "name": "MiniData",    "detail": "",            "file": "mini_env/taskset.py", "line": 3},
   {"kind": "config",  "name": "MiniConfig",  "detail": "",            "file": "mini_env/taskset.py", "line": 14},
   {"kind": "reward",  "name": "correct",     "detail": "weight 0.75", "file": "mini_env/taskset.py", "line": 12},
   {"kind": "reward",  "name": "polite",      "detail": "weight 1.0",  "file": "mini_env/taskset.py", "line": 14},
   {"kind": "metric",  "name": "length",      "detail": "",            "file": "mini_env/taskset.py", "line": 10},
   {"kind": "tools",   "name": "toolsets()",  "detail": "",            "file": "mini_env/taskset.py", "line": 8},
   {"kind": "load",    "name": "load()",      "detail": "",            "file": "mini_env/taskset.py", "line": 18}
 ],
 "skipped": []}
```

(Line numbers above are illustrative; the test reads them from the fixture with a helper that finds the `def`/`class` line.)

The scan, in pseudocode:

```
for each *.py under src, sorted, skipping any path part starting "." and files > 1,000,000 bytes:
    try: tree = ast.parse(bytes)      # SyntaxError/ValueError/UnicodeDecodeError -> skipped.append(rel); continue
    for node in ast.walk(tree) where ClassDef:
        base_names = last dotted segment of each base, with any subscript stripped
                     (vf.Taskset[MiniTask, MiniConfig] -> "Taskset")
        kind = first match: Taskset->taskset, Task->task, TaskData->data,
               TasksetConfig|TaskConfig->config, Harness->harness, Env|SingleAgentEnv->env
        if kind: row(kind, node.name, line=node.lineno)
        if kind == "task":
            for fn in node.body where (Async)FunctionDef:
                for dec in fn.decorator_list:
                    dname = last dotted segment of dec (or of dec.func when dec is a Call)
                    reward -> row("reward", fn.name, "weight W") where W = the `weight` keyword if it is a numeric
                              literal, else 1.0 when absent, else "weight ?" 
                    metric -> row("metric", fn.name);  stop -> row("stop", fn.name)
                if fn.name == "toolsets": row("tools", "toolsets()")
                if fn.name == "validate": row("validate", "validate()")
        if kind == "taskset": the method named load -> row("load", "load()")
    legacy rows (emitted for every file, they simply do not occur in v1 code):
        top-level FunctionDef named load_environment -> row("entry", "load_environment()")
        inside it: a Return whose value is a Call -> row("env", <last dotted segment of the callee>)
        any Call whose callee's last segment is "Rubric": for the keyword `funcs` when it is a list of Names,
            row("reward", name, "weight W") with W from the same index of keyword `weights` if a numeric literal
            list of equal length, else "weight 1.0"; file/line = that function's own def if it is defined
            in the same file, else the Rubric call's line
    exports: string elements of any top-level `__all__ = [...]`
rows sorted by kind order [taskset, task, data, config, env, harness, entry, reward, metric, stop, tools, validate, load], then file, then line
```

- [ ] **Step 1: Failing tests:** v1 fixture yields exactly the nine rows above by `(kind, name, detail)`, each `line` pointing at a line of the file that contains the name; legacy fixture yields `("entry","load_environment()","")`, `("env","SingleTurnEnv","")`, `("reward","exact","weight 1.0")`, `("reward","brevity","weight 0.2")` and `generation == "legacy"`; a copy of the v1 fixture with an extra `broken.py` containing `def (` lists `broken.py` in `skipped` and still returns nine rows; a file of invalid UTF-8 bytes is skipped, not fatal; an empty directory returns `rows == []`, `generation == "legacy"`, no exception; a `.venv/lib/x.py` inside src is not scanned.
- [ ] **Step 2:** fail. **Step 3:** implement. The `anatomy ENV [--json]` handler pulls first if the environment is not in the cache, then prints JSON or the aligned text block from the spec (`kind  name (detail)  file:line`).
- [ ] **Step 4:** pass. For real: `./tbrun.py vf anatomy primeintellect/general-agent`; expected rows include `taskset  GeneralAgentSolverTaskset  general_agent/taskset.py:116` and `reward  solved (weight 1.0)  general_agent/taskset.py:85`.
- [ ] **Step 5: Commit** `tbvf: static anatomy of an environment, with file and line`.

---

### Task 5: consent, install and the task list

**Files:** Create `vf_probe.py`. Modify `tbvf.py`, `test_tbvf.py`.

**Interfaces — produces:**

```python
CONSENT_TEXT = ("Installing runs this environment's Python code on this Mac.\n"
                "You can read all of it first:  tbrun vf anatomy {slug}   or the files tab in tbrun start.")
def has_consent(env_dir: Path) -> bool            # env_dir/"consented" exists
def give_consent(env_dir: Path) -> None
def ensure_consent(env_dir: Path, slug: str, yes: bool, *, ask=input, out=sys.stderr) -> bool
    # consented -> True. yes -> give, True. Otherwise print CONSENT_TEXT, ask "Install? [y/N] ";
    # only "y"/"yes" (any case) gives consent. EOFError or a non-tty stdin without --yes -> False.
def install_argv(env_dir: Path) -> list[list[str]]
    # [["uv","venv","--python","3.12",str(env_dir/"venv")],
    #  ["uv","pip","install","--python",str(env_dir/"venv"/"bin"/"python"),"-e",str(env_dir/"src")]]
def install(env_dir: Path, *, run=subprocess.run) -> str | None      # error line or None; skips when venv/bin/python exists
                                                                      # and venv/.installed exists; writes venv/.installed on success;
                                                                      # on failure removes venv/ so a half install is never reused
def tasks_argv(env_dir: Path, taskset_id: str, limit: int) -> list[str]
    # [str(env_dir/"venv"/"bin"/"python"), "-I", str(PROBE), "tasks", taskset_id, "--limit", str(limit)]
def tasks(env_dir: Path, limit: int = 200, *, run=subprocess.run) -> dict
```

`taskset_id` is `project_meta(src)["name"]`. `PROBE` is `Path(__file__).resolve().parent / "vf_probe.py"`.

`tasks()` result, also what `tbrun vf tasks ENV --json` prints:

```json
{"env": "primeintellect/general-agent@0.1.0", "limit": 200, "truncated": false, "error": null,
 "tasks": [{"idx": 0, "key": "…", "name": "sum-0", "summary": "What is 0+0?",
            "prompt": "What is 0+0?", "system_prompt": null, "data": {"answer": "0"}}]}
```

Rules: generation `legacy` → `{"tasks": [], "error": "old API: tasks are read-only for now"}` without running anything. Probe timeout 120 s. Probe exit non-zero, timeout, or stdout not JSON → `error` is the last non-empty stderr line (or `timed out after 120s`) and nothing is cached. Success is written to `env_dir/"tasks.json"` and served from there on later calls unless `--refresh` is passed. `summary` = `name` when set, otherwise the first 120 characters of `prompt` with whitespace collapsed. In `data`, every string longer than 4,000 characters is cut and suffixed `… (+N chars)`; keys already shown elsewhere (`prompt`, `system_prompt`, `idx`, `name`) are left out.

`vf_probe.py` (runs under the environment's Python; may import `verifiers`):

```
tasks <taskset_id> --limit N:
    from verifiers.v1.utils import loaders
    cfg = loaders.taskset_config_type(taskset_id)(id=taskset_id)
    ts  = loaders.load_taskset(cfg)
    rows = []
    for i, task in enumerate(itertools.islice(iter(ts), N + 1)):
        d = task.data
        rows.append({idx: d.idx if d.idx is not None else i, key: task.key, name: d.name,
                     prompt: d.prompt_text, system_prompt: d.system_prompt,
                     data: d.model_dump(mode="json", exclude={"prompt","system_prompt","idx","name"})})
    truncated = len(rows) > N; rows = rows[:N]
    print(json.dumps({"tasks": rows, "truncated": truncated}, default=str))
    any exception: print the traceback to stderr, exit 1
```

Summary and string cutting happen in `tbvf.tasks()`, not in the probe, so they are unit-tested without verifiers. If `loaders` has moved in an installed verifiers version, the probe's failure surfaces through the normal `error` path; do not add fallbacks.

- [ ] **Step 1: Failing tests:** `ensure_consent` for each branch (already consented; `yes=True` writes the file; `ask` returns `"y"`, `"N"`, `""`; `ask` raises `EOFError`); `install_argv` exact; `install` with a fake `run` whose second command fails removes `venv/` and returns the error line; `install` twice calls `run` only the first time; `tasks_argv` exact, including `-I`; `tasks` with a fake `run` printing two rows returns them with `summary` set and writes `tasks.json`; a row whose `data` holds a 5,000-character string comes back cut to 4,000 plus `… (+1000 chars)`; a fake `run` that exits 1 with stderr `KeyError: 'HF_TOKEN'` gives `error == "KeyError: 'HF_TOKEN'"` and no `tasks.json`; a fake `run` raising `subprocess.TimeoutExpired` gives `timed out after 120s`; stdout `not json` gives an error and no cache; a legacy env dir returns the read-only message and never calls `run`; `tbvf.main(["tasks", "x/mini-env"])` without consent and with stdin not a tty returns 1 and never calls `run`.
- [ ] **Step 2:** fail. **Step 3:** implement `vf_probe.py` and the functions. Handlers: `install ENV [-y]` → pull if needed, `ensure_consent`, print each `$` command, `install`. `tasks ENV [--json] [--limit 200] [--refresh] [-y]` → pull if needed, `ensure_consent`, install if needed, `tasks`. Text output: `idx  name-or-summary` per row, then the prompt of the first task indented, then `N tasks (more exist)` when truncated.
- [ ] **Step 4:** tests pass.
- [ ] **Step 5: One real check, which runs third-party code and so needs the owner's go-ahead at execution time.** `./tbrun.py vf tasks primeintellect/general-agent --limit 5` and answer `y`. Expected: five rows. If this environment's `load()` needs Docker, network or a secret, record the error text in the commit body and repeat with the first `v1` environment from `./tbrun.py vf hub --tag v1` whose README describes a plain dataset. If the owner declines, skip this step and say so in the final report.
- [ ] **Step 6: Commit** `tbvf: consent, isolated install and the task list`. Update `.github/workflows/ci.yml` to run `python -m unittest test_tbrun test_tbvf -v`.

---

### Task 6: Rust data layer for verifiers

**Files:** Create `tbtui/src/vf.rs`. Modify `tbtui/src/main.rs` (`mod vf;`).

**Interfaces — consumes** the JSON of Tasks 2, 4, 5. **Produces:**

```rust
#[derive(Debug, Clone, PartialEq)] pub enum Generation { V1, Legacy }
#[derive(Debug, Clone)] pub struct HubEnv { pub id: String, pub description: String, pub version: String,
    pub stars: u64, pub tags: Vec<String>, pub generation: Generation, pub pulled: bool, pub installed: bool }
#[derive(Debug, Clone, Default)] pub struct HubPage { pub total: usize, pub page: usize, pub per_page: usize,
    pub environments: Vec<HubEnv>, pub cached_age_s: Option<u64>, pub error: Option<String> }
#[derive(Debug, Clone)] pub struct AnatomyRow { pub kind: String, pub name: String, pub detail: String, pub file: String, pub line: usize }
#[derive(Debug, Clone, Default)] pub struct Anatomy { pub version: String, pub generation_v1: bool,
    pub verifiers_req: Option<String>, pub rows: Vec<AnatomyRow>, pub skipped: Vec<String> }
#[derive(Debug, Clone)] pub struct VfTask { pub idx: usize, pub key: String, pub summary: String,
    pub prompt: String, pub system_prompt: Option<String>, pub data_pretty: String }
#[derive(Debug, Clone, Default)] pub struct VfTasks { pub tasks: Vec<VfTask>, pub truncated: bool, pub error: Option<String> }
#[derive(Debug, Clone, Default)] pub struct HubQuery { pub search: String, pub v1_only: bool, pub sort: usize }  // index into SORTS
pub const SORTS: [&str; 4] = ["stars", "updated_at", "created_at", "name"];

pub fn parse_hub(json: &str) -> Result<HubPage, String>
pub fn parse_anatomy(json: &str) -> Result<Anatomy, String>
pub fn parse_tasks(json: &str) -> Result<VfTasks, String>
pub fn vf_argv(tbrun_py: &Path, args: &[&str]) -> Vec<String>          // ["python3", <tbrun_py>, "vf", args...]
pub fn hub_args(q: &HubQuery, page: usize) -> Vec<String>              // ["hub","--json","--sort",S,"--page",N] + ["--search",s]? + ["--tag","v1"]?
pub fn fetch_hub(tbrun_py: &Path, q: &HubQuery, page: usize) -> HubPage  // never panics: any failure becomes HubPage{error: Some(..)}
pub fn pull_and_anatomy(tbrun_py: &Path, id: &str) -> Result<(PathBuf, Anatomy), String>   // runs `vf anatomy ID --json`; src dir from `vf pull` output is not parsed:
pub fn src_dir(id: &str, version: &str) -> PathBuf                     // $BENCHTOP_VF_CACHE or ~/.cache/benchtop/vf, /envs/<owner>__<name>@<version>/src
pub fn fetch_tasks(tbrun_py: &Path, id: &str, consent: bool) -> VfTasks  // `vf tasks ID --json` plus "-y" only when consent is true
pub fn commands_for(id: &str, version: &str, generation_v1: bool, task_key: Option<&str>) -> Vec<(String, String)>
```

`data_pretty` is the task's `data` object pretty-printed with two-space indent. `commands_for` returns `(what it does, command)` pairs, in this order: `("details and install commands", "prime env info ID")`, `("download the source", "prime env pull ID")`, `("what benchtop ran", "tbrun vf anatomy ID")`, and for v1 only `("check the config without running", "vf-run NAME --dry-run")` and, when `task_key` is set, `("run just this task (needs a model endpoint)", "vf-run NAME --select.keys KEY -m MODEL")`. `NAME` is the part of the id after `/`.

- [ ] **Step 1: Failing tests** (inline `#[cfg(test)]`, using `include_str!` on `../../testdata/vf/hub-page.json` and on two small JSON files this task adds, `testdata/vf/anatomy.json` and `testdata/vf/tasks.json`, generated by running Task 4 and Task 5 code on the fixtures): `parse_hub` gives both generations and non-empty ids; `parse_hub("<html>")` is `Err`; a row missing `stars`/`tags` parses with `0`/`[]`; `parse_anatomy` gives nine rows with `line > 0`; `parse_tasks` on `{"tasks":[],"error":"x"}` gives `error == Some("x")`; `hub_args` for `{search:"math", v1_only:true, sort:3}` page 2 equals `["hub","--json","--sort","name","--page","2","--search","math","--tag","v1"]`; `commands_for("a/b","1.0",false,None)` has three entries and none contains `vf-run`; `src_dir` honours `BENCHTOP_VF_CACHE`.
- [ ] **Step 2:** `cargo test --manifest-path tbtui/Cargo.toml vf::` fails. **Step 3:** implement with `serde_json::Value` lookups (missing fields default; no derive needed). **Step 4:** tests pass and `cargo clippy --manifest-path tbtui/Cargo.toml --release -- -D warnings` is clean.
- [ ] **Step 5: Commit** `tbtui: read hub, anatomy and task JSON from tbrun vf`.

---

### Task 7: source switch and the hub browser

**Files:** Modify `tbtui/src/app.rs`, `tbtui/src/ui.rs`, `tbtui/src/main.rs`, `tbrun.py` (`cmd_start` passes `--source` when given `tbrun start --source verifiers`).

**Interfaces — produces (in `app.rs`):**

```rust
#[derive(Debug, Clone, Copy, PartialEq)] pub enum Source { Harbor, Verifiers }
// Overlay gains: Hub, HubSearch, Consent
// App gains:
pub source: Source,
pub hub: vf::HubPage,            // rows accumulated across pages
pub hub_query: vf::HubQuery,
pub hub_sel: usize,
pub hub_loading: bool,
hub_rx: Option<mpsc::Receiver<(usize /*page*/, vf::HubPage)>>,
pub vf_env: Option<VfEnv>,       // the opened environment
pub struct VfEnv { pub id: String, pub anatomy: vf::Anatomy, pub src: PathBuf, pub tasks: vf::VfTasks, pub loading: Option<&'static str> }
```

Behaviour:

1. `s` in the main view (no overlay, not in filter mode) toggles `source`. Harbor state (`dataset`, `tasks`, `task_sel`, `filter`, caches) is left untouched; switching back restores it exactly. On the first switch to Verifiers the hub overlay opens and page 1 loads.
2. `d` opens `Overlay::Dataset` in Harbor (unchanged) and `Overlay::Hub` in Verifiers.
3. Hub overlay keys: `↑↓`/`jk` move; `/` enters `HubSearch` (typing edits `hub_query.search`, `enter` reloads from page 1, `esc` cancels); `o` cycles `hub_query.sort` and reloads; `g` toggles `v1_only` and reloads; `enter` opens the selected environment (Task 8); `esc` closes. When `hub_sel` is within 5 rows of the end and `environments.len() < total` and nothing is loading, the next page loads and is appended.
4. Every load runs `vf::fetch_hub` on a thread and is collected in `on_tick` (the pattern `start_download`/`download_rx` already uses). A reload clears the list and drops any in-flight result whose query no longer matches (compare page 1 arrival against a generation counter).
5. `hub.error` shows as the overlay's last line in red; `cached_age_s` shows as `cached Nm ago`.
6. `tbrun_py == None` in Verifiers: the overlay shows `tbrun.py not found - verifiers browsing needs it` and loads nothing.

Rendering (`ui.rs`, new `draw_hub`): title `VERIFIERS · hub · {total} environments · sort: {sort} · {v1 only|all}`; two lines per row — `★{stars:>3} {id:<40} v{version:<8} {v1|legacy} {pulled · installed flags}` then the description truncated to the width, dim; footer `/ search  o sort  g v1 only  enter open  esc close`. `draw_header` shows `HARBOR | VERIFIERS` with the active one highlighted. `draw_help` gains the `s` line and a short verifiers block.

- [ ] **Step 1: Failing tests** in `app.rs`'s test module, built on the existing `app()` helper (set `hub` rows by hand; no threads):

```rust
#[test] fn s_switches_source_and_leaves_harbor_state_alone()      // task_sel, filter, dataset identical after s, s
#[test] fn d_opens_the_hub_in_verifiers_and_the_dataset_picker_in_harbor()
#[test] fn hub_arrows_move_and_clamp_at_both_ends()
#[test] fn g_toggles_v1_only_and_resets_selection_to_the_top()
#[test] fn o_cycles_through_all_four_sorts_and_wraps()
#[test] fn search_text_is_committed_on_enter_and_discarded_on_esc()
#[test] fn s_while_typing_a_filter_types_the_letter_instead_of_switching()
#[test] fn a_stale_hub_result_for_an_old_query_is_dropped()        // feed a result tagged with an old generation counter
#[test] fn empty_hub_with_an_error_does_not_panic_on_enter()
```

To keep these free of subprocesses, the functions that spawn threads take the work as a closure field on `App` defaulting to the real `vf::fetch_hub`, or the tests call the state-changing halves directly; pick whichever leaves `on_key_hub` free of IO.

- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test` and clippy clean; all pre-existing tests still pass.
- [ ] **Step 5: Look at it.** `./tbrun.py start --source verifiers`: the hub list appears within a few seconds, scrolling past row 45 loads more, `g` narrows to v1, `/math` searches, `s` returns to Harbor with the old task list intact.
- [ ] **Step 6: Commit** `tbtui: a source switch and a browsable hub of verifiers environments`.

---

### Task 8: the environment view

**Files:** Modify `tbtui/src/app.rs`, `tbtui/src/ui.rs`.

**Interfaces — consumes** Task 6 and 7. **Produces:** `DetailTab` gains `Anatomy`, `Task`, `Command`; a method `pub fn detail_tabs(&self) -> &'static [DetailTab]` returning `[Describe, Files]` for Harbor and `[Anatomy, Task, Files, Command]` for Verifiers. `DETAIL_TABS` is removed and every user (`step_detail_tab`, digit keys, tab bar drawing) goes through `detail_tabs()`; digits `1`–`4` select by position.

Behaviour:

1. **Opening.** `enter` in the hub closes the overlay, sets `vf_env.loading = Some("pulling")`, and runs `vf::pull_and_anatomy` on a thread. On success: `vf_env` is filled, `detail_tab = Anatomy`, the left list shows one row `THE ENVIRONMENT` followed by tasks (none yet). On failure: status line shows the error; the hub reopens.
2. **Left list.** Row 0 is the environment itself. If the environment is v1 and has no tasks loaded, row 1 is a hint row: `i  list this environment's tasks (installs it)`. Legacy: hint row reads `old API: tasks are read-only for now`. After tasks load, rows are `{idx:>4}  {summary}`; `/` filters on summary, reusing `filter`/`filter_mode`. If `truncated`, a last row reads `first 200 shown`.
3. **`i`** on a v1 environment opens `Overlay::Consent` with the spec's two-line text; `i` or `y` confirms, `esc` cancels. Confirming sets `loading = Some("installing")` and runs `vf::fetch_tasks(.., consent = true)` on a thread. If the environment is already installed (hub row flag, or `venv/.installed` exists under the env dir) the overlay is skipped and `consent = false` is passed. `tasks.error` shows in the list pane in red with the tasks left empty.
4. **Anatomy tab.** Header line `ANATOMY  {id}@{version}   {v1 API|old API}   needs {verifiers_req}`; then one line per row: `{kind:<8} {name} {(detail)}` left, `{file}:{line}` right-aligned; then `skipped: …` if any; then a rule and the README (`src/README.md`, via the existing `prose_lines`). With `Focus::Detail`, `↑↓` move a row cursor (`anatomy_sel`) through the anatomy rows and then scroll the README; `enter` on a row opens `Overlay::Files` on that file with `file_scroll = line.saturating_sub(3)`.
5. **Task tab.** For the selected task: `key`, `idx`, then `SYSTEM` (if any), `PROMPT`, `DATA` (`data_pretty`, highlighted as JSON through `highlight::highlight("data.json", ..)`). On row 0 it shows the task count and the hint from point 2.
6. **Files tab and `F`.** Unchanged code path, pointed at the environment: `files_for_selected` and `browsed_file` use `vf_env.src` and a cache key of the environment id when `source == Verifiers` (the same listing for every row). `listing_rank` gains: `README.md` first, `pyproject.toml` second, in Verifiers only (pass a flag; do not change Harbor's order).
7. **Command tab.** The pairs from `vf::commands_for(id, version, generation_v1, selected task key)`, each as a dim description line and a `$ command` line.
8. **`enter` on a task row** does not start a run. It switches to the Command tab and sets the status `running verifiers environments arrives in the next part - the command is on this tab`. The Harbor wizard is unreachable while `source == Verifiers`.
9. Footer in Verifiers: `↑↓ move  1-4 tabs  f focus  F files  i tasks  / filter  d hub  s harbor  ? help`.

- [ ] **Step 1: Failing tests** (state only; build a `VfEnv` by hand from `vf::parse_anatomy`/`parse_tasks` on the fixtures):

```rust
#[test] fn verifiers_has_four_tabs_and_harbor_still_has_two()
#[test] fn digit_4_selects_command_in_verifiers_and_is_ignored_in_harbor()
#[test] fn enter_on_an_anatomy_row_opens_that_file_scrolled_to_its_line()     // overlay == Files, file_sel points at row.file, file_scroll == line-3
#[test] fn an_anatomy_row_whose_file_is_missing_from_the_listing_sets_a_status_and_opens_nothing()
#[test] fn enter_on_a_task_never_opens_the_harbor_wizard()                     // overlay stays None, detail_tab == Command
#[test] fn i_on_a_legacy_environment_does_not_open_consent()
#[test] fn i_on_an_installed_environment_skips_consent()
#[test] fn esc_on_consent_leaves_nothing_loading()
#[test] fn the_task_filter_matches_summaries_and_keeps_the_environment_row()
#[test] fn files_listing_puts_readme_then_pyproject_first_only_for_verifiers()
#[test] fn switching_environment_resets_tab_scroll_and_file_selection()
#[test] fn an_environment_with_zero_anatomy_rows_renders_the_readme_only()    // draw into a ratatui TestBackend 100x30; assert no panic and "ANATOMY" present
#[test] fn a_30_column_terminal_does_not_panic()                               // TestBackend 30x10 for hub, anatomy, task, command
```

- [ ] **Step 2:** fail. **Step 3:** implement, splitting `ui.rs` additions into `draw_vf_detail`, `anatomy_text`, `vf_task_text`, `command_text`. **Step 4:** `cargo test`, clippy clean.
- [ ] **Step 5: End-to-end pass by hand**, recorded in the commit body: `./tbrun.py start --source verifiers` → open `primeintellect/general-agent` → anatomy shows taskset, task, reward `solved`, metric `checks` → `f`, move to `reward solved`, `enter` lands on the `@vf.reward` line → `3` shows files with `README.md` first → `4` shows the commands → open a legacy environment (for example `arcee-ai/ifeval`) and see `entry load_environment()` and the read-only hint → `s` back to Harbor and run nothing. If the owner approved Task 5 Step 5, also press `i` and read a task.
- [ ] **Step 6: Commit** `tbtui: read a verifiers environment - anatomy, tasks, files, commands`.

---

### Task 9: documentation

**Files:** Modify `README.md`.

- [ ] **Step 1:** Add a section `## Verifiers environments` after "The full-screen UI": what it does in three sentences; `uv tool install prime` as the one extra requirement and a line that no Prime account is needed for browsing; the five `tbrun vf` commands with one line each; the key table for the verifiers side; the sentence "Listing tasks installs the environment into its own folder under `~/.cache/benchtop/vf/` and runs its code; benchtop asks first, once per version"; and "Running environments is not built yet." Update the opening paragraph's "benchtop drives Harbor" sentence to name both.
- [ ] **Step 2:** `python3 -m unittest test_tbrun test_tbvf -v`, `cargo test --manifest-path tbtui/Cargo.toml`, `cargo clippy --manifest-path tbtui/Cargo.toml --release -- -D warnings`. Expected: all green.
- [ ] **Step 3: Commit** `docs: verifiers browsing in the README`.
