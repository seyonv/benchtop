#!/usr/bin/env python3
"""tbrun - run a Harbor benchmark job and say plainly what is being run.

`harbor run` takes three independent things and tells you almost nothing about
what it picked:

    -d {dataset}   which tasks
    -a {agent}     the HARNESS - the loop, tools and prompts. No brain.
    -m {model}     the LLM the harness calls

Leave out -a and you silently get `oracle`, which runs each task's own
reference solution and never touches a model. That is a useful run - it checks
your Docker setup against the benchmark - but it measures no agent at all.

tbrun prints who is actually running before it starts, streams harbor's own
output untouched, and decodes result.json into something readable afterward.

    ./tbrun.py start
    ./tbrun.py run -a oracle
    ./tbrun.py run -a terminus-2 -m claude-haiku-4-5 -n 4
    ./tbrun.py run -a my_harness.adapter:MyAgent -m claude-haiku-4-5
    ./tbrun.py report                  # newest job in jobs/
    ./tbrun.py report jobs/2026-08-31__13-50-24
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass, field
from fnmatch import fnmatch
from pathlib import Path

DEFAULT_DATASET = "terminal-bench/terminal-bench-2-1"
# Absolute, so `tbrun` on your PATH writes to and reads from the same jobs/
# no matter which directory you happen to be standing in. Override with
# --jobs-dir if you cloned somewhere you would rather not accumulate run output.
DEFAULT_JOBS_DIR = str(Path(__file__).resolve().parent / "jobs")

# Agents that solve tasks without an LLM. Passing -m to these does nothing.
NO_MODEL_AGENTS = {
    "oracle": "runs the task's own reference solution - the score ceiling",
    "nop": "does nothing at all - the score floor",
}

# Not exhaustive; harbor ships ~40. These are the ones worth recognising.
KNOWN_AGENTS = {
    "terminus-2": "Terminal-Bench's own reference harness",
    "terminus-1": "Terminal-Bench's older reference harness",
    "mini-swe-agent": "~100-line minimal harness - the classic reading reference",
    "swe-agent": "the SWE-agent harness",
    "claude-code": "Claude Code driving the container",
    "codex": "OpenAI Codex CLI",
    "openhands": "OpenHands",
    "aider": "aider",
}

# Harnesses that run litellm inside the container and hand it the model name
# untouched, so it must carry its provider. terminus-2 resolves a bare
# `claude-sonnet-5` host-side; mini-swe-agent raises
# "Model name must be in the format provider/model_name" - but only after
# building the container and installing itself, which is a slow way to learn
# about a typo.
PROVIDER_PREFIXED_AGENTS = {"mini-swe-agent"}


def provider_prefix_check(agent: str, model: str | None) -> Check | None:
    if agent not in PROVIDER_PREFIXED_AGENTS or not model or "/" in model:
        return None
    return Check("model id", False,
                 f"{agent} needs a provider prefix - try anthropic/{model} "
                 f"or openai/{model}")


# Substring -> env var the vendor's SDK reads. Only used to warn about a
# missing key before you burn an hour discovering it.
MODEL_KEY_HINTS = [
    ("claude", "ANTHROPIC_API_KEY"),
    ("gpt", "OPENAI_API_KEY"),
    ("o1", "OPENAI_API_KEY"),
    ("o3", "OPENAI_API_KEY"),
    ("gemini", "GOOGLE_API_KEY"),
]


@dataclass
class AgentInfo:
    name: str
    summary: str
    uses_llm: bool
    is_custom: bool = False


def describe_agent(name: str) -> AgentInfo:
    if name in NO_MODEL_AGENTS:
        return AgentInfo(name, NO_MODEL_AGENTS[name], uses_llm=False)
    if ":" in name:
        return AgentInfo(name, "your own harness (import path)",
                         uses_llm=True, is_custom=True)
    return AgentInfo(name, KNOWN_AGENTS.get(name, "harbor built-in agent"),
                     uses_llm=True)


def key_var_for(model: str | None) -> str | None:
    if not model:
        return None
    # Local models never need a key - and `ollama/gpt-oss` must not match "gpt".
    if model.startswith("ollama/"):
        return None
    low = model.lower()
    for needle, var in MODEL_KEY_HINTS:
        if needle in low:
            return var
    return None


# Mirrors tbtui's data::auth_status / data::launch_env - keep the rules in
# lockstep. Subscription logins beat per-call API keys where the harness
# supports them, because the whole point of the login is not billing per token.


def codex_auth_path(home: Path | None = None) -> Path:
    return (home or Path.home()) / ".codex" / "auth.json"


def auth_status(agent: str, model: str, env: dict[str, str] | None = None,
                home: Path | None = None) -> Check | None:
    """How this (harness, model) pair will authenticate; None if unknown."""
    env = os.environ if env is None else env
    if model.startswith("ollama/"):
        return Check("auth", True, "local, free")
    var = key_var_for(model)
    if var == "ANTHROPIC_API_KEY":
        if agent == "claude-code" and env.get("CLAUDE_CODE_OAUTH_TOKEN"):
            return Check("auth", True, "subscription (oauth)")
        if env.get(var):
            return Check("auth", True, "API key")
        return Check("auth", False,
                     "no auth - ANTHROPIC_API_KEY or `claude setup-token`")
    if var == "OPENAI_API_KEY":
        if agent == "codex" and codex_auth_path(home).is_file():
            return Check("auth", True, "codex login (subscription)")
        if env.get(var):
            return Check("auth", True, "API key")
        return Check("auth", False, "no auth - OPENAI_API_KEY or `codex login`")
    if var:
        set_ = bool(env.get(var))
        return Check("auth", set_, "API key" if set_ else f"no auth - {var} not set")
    return None


def launch_env(agent: str, env: dict[str, str] | None = None,
               home: Path | None = None) -> dict[str, str]:
    """Env vars to add to the harbor process so subscriptions are used."""
    env = os.environ if env is None else env
    extra: dict[str, str] = {}
    if agent == "codex" and codex_auth_path(home).is_file():
        extra["CODEX_FORCE_AUTH_JSON"] = "1"
    if (agent == "claude-code" and env.get("CLAUDE_CODE_OAUTH_TOKEN")
            and not env.get("ANTHROPIC_API_KEY")):
        extra["CLAUDE_FORCE_OAUTH"] = "1"
    return extra


# ---------------------------------------------------------------- invocation


def build_argv(dataset: str, agent: str, model: str | None, n_concurrent: int,
               n_attempts: int, jobs_dir: str,
               extra: list[str] | None = None,
               local_path: Path | None = None) -> list[str]:
    """`harbor run` argv. `local_path` swaps -d for -p.

    That matters more than it looks: `harbor run -d NAME` re-resolves the
    dataset into a fresh ~/.cache/harbor/tasks/<id>/ of its own and builds from
    there, so it never sees the retargeted Dockerfiles in the download cache.
    -p points it at the directory tbrun actually edited. The job's eval key is
    taken from the directory name, which is the dataset name, so reports read
    the same either way.
    """
    source = ["-p", str(local_path)] if local_path else ["-d", dataset]
    argv = ["harbor", "run", *source, "-a", agent]
    if model and describe_agent(agent).uses_llm:
        argv += ["-m", model]
    argv += ["-n", str(n_concurrent), "-o", jobs_dir]
    if n_attempts > 1:
        argv += ["-k", str(n_attempts)]
    return argv + list(extra or [])


@dataclass
class Check:
    label: str
    ok: bool
    detail: str = ""


def preflight(agent: str, model: str | None,
              env: dict[str, str] | None = None,
              home: Path | None = None) -> list[Check]:
    """Environment checks only. Tool probing lives in probe_tools()."""
    env = os.environ if env is None else env
    checks: list[Check] = []
    info = describe_agent(agent)
    if info.uses_llm:
        if not model:
            checks.append(Check("model", False, f"{agent} needs -m; none given"))
            return checks
        prefix = provider_prefix_check(agent, model)
        if prefix:
            checks.append(prefix)
        check = auth_status(agent, model, env, home)
        if check:
            for k, v in launch_env(agent, env, home).items():
                check.detail += f" - will set {k}={v}"
            checks.append(check)
    return checks


def native_check(res: NativeResult) -> Check:
    """The substrate a run will get, as a banner line.

    Not a failure when it is False - emulation does work, it is just slow
    enough that task.toml's budgets stop meaning what they say.
    """
    return Check("images", res.native, res.reason)


def probe_tools() -> list[Check]:
    checks = [Check("harbor", shutil.which("harbor") is not None,
                    shutil.which("harbor") or "not on PATH")]
    try:
        subprocess.run(["docker", "info"], capture_output=True, timeout=20,
                       check=True)
        checks.append(Check("docker", True, "running"))
    except Exception as exc:  # noqa: BLE001 - any failure means "unusable"
        checks.append(Check("docker", False, f"not usable ({type(exc).__name__})"))
    return checks


PACKAGE_CACHE = Path.home() / ".cache" / "harbor" / "tasks" / "packages"


def cache_candidates(dataset: str) -> list[str]:
    """Directory names harbor might have cached `dataset` under.

    Harbor stores `terminal-bench/terminal-bench-2-1` under `terminal-bench`
    but `humanevalfix` under `humanevalfix`, so both the leaf and the org part
    are worth trying. Matching is exact: `swe-bench-2-1` must never resolve to
    a directory called `swe-bench`.
    """
    name = dataset.split("@")[0]
    parts = [p for p in name.split("/") if p]
    if not parts:
        return []
    names = [parts[-1]]
    if len(parts) > 1:
        names.append(parts[0])
    return list(dict.fromkeys(names))


def cached_dir(dataset: str, root: Path | None = None) -> Path | None:
    root = root or PACKAGE_CACHE
    if not root.is_dir():
        return None
    for name in cache_candidates(dataset):
        path = root / name
        if path.is_dir():
            return path
    return None


@dataclass(frozen=True)
class CachedTask:
    """One downloaded task: the name harbor filters on, and the dir holding it.

    Harbor writes two layouts and both are live in an ordinary cache:

        flat       <dataset>/<task>/task.toml
        versioned  <dataset>/<task>/<content-hash>/task.toml

    `name` is the task either way - it is what -i and -x match against - while
    `path` is where task.toml and environment/ actually sit, which is the
    version dir in the second case.
    """

    name: str
    path: Path


TASK_MANIFESTS = ("task.toml", "task.yaml", "task.yml")


def _has_manifest(path: Path) -> bool:
    return any((path / m).exists() for m in TASK_MANIFESTS)


def cached_task_dirs(dataset: str, root: Path | None = None) -> list[CachedTask]:
    """Every task harbor has downloaded for `dataset`, in either layout."""
    pkg = cached_dir(dataset, root)
    if pkg is None:
        return []
    tasks: list[CachedTask] = []
    for entry in sorted(pkg.iterdir()):
        if not entry.is_dir():
            continue
        if _has_manifest(entry):
            tasks.append(CachedTask(entry.name, entry))
            continue
        for child in sorted(entry.iterdir()):
            if child.is_dir() and _has_manifest(child):
                tasks.append(CachedTask(entry.name, child))
                break
    return tasks


def count_cached_tasks(dataset: str, root: Path | None = None) -> int | None:
    """Count task dirs harbor has already downloaded, if any."""
    return len(cached_task_dirs(dataset, root)) or None


def download_argv(dataset: str) -> list[str]:
    """`harbor download` exports into the CWD unless -o says otherwise, so -o
    is not optional here - without it a dataset lands in whatever directory
    you happened to be standing in."""
    return ["harbor", "download", dataset, "-o", str(PACKAGE_CACHE)]


# ------------------------------------------------------- native task images
#
# SWE-bench's harbor packages pin amd64 images:
#
#     FROM swebench/sweb.eval.x86_64.django_1776_django-15098:latest
#
# On an arm64 host docker refuses those outright - "no match for platform in
# manifest" - so SWE-bench does not run at all here until the images are
# retargeted. Forcing emulation with DOCKER_DEFAULT_PLATFORM works but is
# worse than it sounds: task.toml budgets `timeout_sec = 3000` for native
# speed, so slow tasks fail and the harness gets blamed for the substrate.
#
# Native swebench/sweb.eval.arm64.* images exist, but not for every instance,
# so retargeting is all-or-nothing over the tasks a run will actually touch:
#
#     scope all native  ->  rewrite, run native
#     any task missing  ->  leave (and undo any prior rewrite) - uniform amd64
#
# A run that straddles both substrates would make elapsed time incomparable
# across its own tasks, which defeats the point of measuring harnesses at all.

IMAGE_ARCHS = ("x86_64", "arm64")


def _arch_re(arch: str) -> "re.Pattern[str]":
    # Anchored at FROM so the commented-out template lines harbor ships above
    # the real one are never matched.
    return re.compile(
        rf"^(\s*FROM\s+swebench/sweb\.eval\.){arch}(\.\S+)", re.MULTILINE)


AMD64_IMAGE_RE = _arch_re("x86_64")
ARM64_IMAGE_RE = _arch_re("arm64")


def native_image_for(dockerfile_text: str) -> str | None:
    """The arm64 image this Dockerfile's amd64 swebench base maps to."""
    match = AMD64_IMAGE_RE.search(dockerfile_text)
    if match is None:
        return None
    return f"swebench/sweb.eval.arm64{match.group(2)}"


def _swap_arch(text: str, want: str) -> tuple[str, bool]:
    """Rewrite a swebench FROM line to `want`. Returns (text, changed)."""
    other = IMAGE_ARCHS[0] if want == IMAGE_ARCHS[1] else IMAGE_ARCHS[1]
    new, n = _arch_re(other).subn(rf"\g<1>{want}\g<2>", text)
    return new, n > 0


def host_is_arm64() -> bool:
    return platform.machine().lower() in ("arm64", "aarch64")


def _docker_manifest_exists(image: str) -> bool:
    try:
        done = subprocess.run(["docker", "manifest", "inspect", image],
                              capture_output=True, timeout=60)
    except Exception:  # noqa: BLE001 - offline, no docker, timeout: all "no"
        return False
    return done.returncode == 0


def all_native_available(images, checker=None, workers: int = 8) -> bool:
    """True only if every image has a native arm64 build on the registry.

    Early-exits on the first miss, which matters twice: a whole-dataset check
    on SWE-bench Verified settles in a handful of calls rather than 500, and
    `docker manifest inspect` counts against Docker Hub's unauthenticated rate
    limit. A checker that raises counts as a miss - failing closed keeps the
    run on one substrate.
    """
    images = list(dict.fromkeys(images))
    if not images:
        return False
    check = checker or _docker_manifest_exists
    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(check, image) for image in images]
        try:
            for future in as_completed(futures):
                try:
                    ok = future.result()
                except Exception:  # noqa: BLE001 - an error is not a yes
                    ok = False
                if not ok:
                    return False
        finally:
            for future in futures:
                future.cancel()
    return True


# -i/-t/-x/-l are not tbrun's flags - they ride through in `extra` and land
# verbatim on harbor's argv - so tbrun has to resolve them itself to know what
# a run will touch.
SELECT_FLAGS = {"-i", "--include-task-name", "-t", "--task"}
EXCLUDE_FLAGS = {"-x", "--exclude-task-name"}
# -l takes the first N in harbor's own ordering. tbrun cannot reproduce that
# ordering, so rather than guess it widens the scope back to the whole dataset
# and forgoes native images for -l runs.
COUNT_FLAGS = {"-l", "--n-tasks"}


def parse_run_scope(dataset: str, extra: list[str] | None = None,
                    root: Path | None = None) -> list[CachedTask]:
    """The tasks a run will actually touch, as far as tbrun can know."""
    tasks = cached_task_dirs(dataset, root)
    if not tasks:
        return []

    select: list[str] = []
    exclude: list[str] = []
    unknowable = False
    tokens = list(extra or [])
    i = 0
    while i < len(tokens):
        flag, sep, inline = tokens[i].partition("=")
        value = inline if sep else (tokens[i + 1] if i + 1 < len(tokens) else None)
        if flag in COUNT_FLAGS:
            unknowable = True
        elif flag in SELECT_FLAGS and value:
            select.append(value)
        elif flag in EXCLUDE_FLAGS and value:
            exclude.append(value)
        else:
            i += 1
            continue
        i += 1 if sep else 2

    def matching(patterns: list[str]) -> list[CachedTask]:
        return [t for t in tasks
                if any(fnmatch(t.name, p) for p in patterns)]

    chosen = tasks if (unknowable or not select) else matching(select)
    if exclude:
        dropped = {t.name for t in matching(exclude)}
        chosen = [t for t in chosen if t.name not in dropped]
    # A pattern matching nothing is a typo, not an empty run - and an empty
    # scope makes "every task has a native image" vacuously true, which would
    # retarget the whole dataset. Widen instead.
    return chosen or tasks


@dataclass
class NativeResult:
    dataset: str
    scope: int        # tasks the run will touch
    amd64: int        # of those, tasks still on an amd64 swebench image
    changed: int      # Dockerfiles actually rewritten
    native: bool      # will the run avoid emulation?
    reason: str
    # True when the run must build from the download cache rather than let
    # harbor re-resolve the dataset - i.e. the tasks now point at an image
    # harbor's own copy does not name. Deliberately not `changed > 0`:
    # retargeting is idempotent, so the second run of the same task rewrites
    # nothing and would otherwise fall back to the stale -d path.
    local: bool = False

    def summary(self) -> str:
        return f"images: {self.reason}"


def _dockerfile(task: CachedTask) -> Path:
    return task.path / "environment" / "Dockerfile"


def retarget_native(dataset: str, extra: list[str] | None = None,
                    root: Path | None = None, dry_run: bool = False,
                    revert: bool = False, checker=None) -> NativeResult:
    """Point a run's tasks at native images, or leave them uniformly emulated.

    Safe to do in harbor's cache: harbor treats a package as downloaded purely
    on directory existence and never re-verifies content hashes, so the edit
    sticks and a re-download undoes it.
    """
    scope = parse_run_scope(dataset, extra, root)
    if not scope:
        return NativeResult(dataset, 0, 0, 0, False, "not downloaded")

    texts: dict[str, tuple[Path, str]] = {}
    for task in scope:
        path = _dockerfile(task)
        try:
            texts[task.name] = (path, path.read_text())
        except OSError:
            continue

    on_amd64 = {n: v for n, v in texts.items() if AMD64_IMAGE_RE.search(v[1])}
    on_arm64 = {n: v for n, v in texts.items() if ARM64_IMAGE_RE.search(v[1])}

    def write(items, want: str) -> int:
        changed = 0
        for path, text in items:
            new, did = _swap_arch(text, want)
            if not did:
                continue
            changed += 1
            if not dry_run:
                path.write_text(new)
        return changed

    if revert:
        changed = write(on_arm64.values(), "x86_64")
        return NativeResult(dataset, len(scope), len(on_amd64) + changed,
                            changed, False,
                            f"reverted {changed} to amd64", local=False)

    if not on_amd64 and not on_arm64:
        return NativeResult(dataset, len(scope), 0, 0, True,
                            "no swebench images, nothing to retarget")
    if not host_is_arm64():
        return NativeResult(dataset, len(scope), len(on_amd64), 0, True,
                            f"host is {platform.machine()}, images already match")
    if not on_amd64:
        return NativeResult(dataset, len(scope), 0, 0, True,
                            f"all {len(on_arm64)} tasks already native arm64",
                            local=True)

    wanted = [native_image_for(text) for _, text in on_amd64.values()]
    if all_native_available([w for w in wanted if w], checker):
        changed = write(on_amd64.values(), "arm64")
        return NativeResult(dataset, len(scope), 0, changed, True,
                            f"retargeted {changed} of {len(scope)} tasks "
                            f"to native arm64", local=True)

    # At least one task has no arm64 build, so the run cannot be uniformly
    # native. Undo any earlier rewrite rather than leave a mixed substrate.
    undone = write(on_arm64.values(), "x86_64")
    missing = len(on_amd64)
    # Measured, not assumed: docker here refuses an amd64-only image outright
    # ("no match for platform in manifest") rather than quietly emulating it,
    # so this is a run that will not start, not merely a slow one.
    return NativeResult(
        dataset, len(scope), missing + undone, undone, False,
        f"{missing + undone} of {len(scope)} tasks are amd64-only; docker will "
        f"refuse them on {platform.machine()} unless you set "
        f"DOCKER_DEFAULT_PLATFORM=linux/amd64 to emulate"
        + (f" (reverted {undone})" if undone else ""))


# ------------------------------------------------------------------- catalog


@dataclass
class DatasetInfo:
    name: str
    tasks: int
    what: str


CATALOG_PATH = Path(__file__).resolve().parent / "datasets.json"
_catalog_cache: list[DatasetInfo] | None = None


def dataset_catalog() -> list[DatasetInfo]:
    """The benchmarks tbrun offers by name, shared with tbtui via datasets.json.

    Not a limit - both tools also take a typed name for anything in the Harbor
    registry."""
    global _catalog_cache
    if _catalog_cache is None:
        try:
            raw = json.loads(CATALOG_PATH.read_text())["datasets"]
        except (OSError, ValueError, KeyError):
            raw = [{"name": DEFAULT_DATASET, "tasks": 89, "what": "general terminal work"}]
        _catalog_cache = [DatasetInfo(d["name"], int(d.get("tasks", 0)),
                                      d.get("what", ""))
                          for d in raw]
    return _catalog_cache


# -------------------------------------------------------------------- report


@dataclass
class EvalSummary:
    agent: str
    dataset: str
    by_reward: dict[float, list[str]] = field(default_factory=dict)
    errored: dict[str, list[str]] = field(default_factory=dict)
    reported_mean: float | None = None
    derived_numerator: float = 0.0
    derived_denominator: int = 0

    @property
    def n_errored(self) -> int:
        return sum(len(v) for v in self.errored.values())

    @property
    def derived_mean(self) -> float | None:
        d = self.derived_denominator
        return self.derived_numerator / d if d else None

    @property
    def reconciles(self) -> bool:
        if self.reported_mean is None or self.derived_mean is None:
            return False
        return abs(self.reported_mean - self.derived_mean) < 1e-9


@dataclass
class RunSummary:
    evals: list[EvalSummary] = field(default_factory=list)
    n_total: int = 0
    n_completed: int = 0
    n_running: int = 0
    n_pending: int = 0
    n_cancelled: int = 0
    finished: bool = False
    started_at: str = ""
    cost_usd: float | None = None
    n_input_tokens: int | None = None
    n_output_tokens: int | None = None

    @property
    def n_never_ran(self) -> int:
        return max(0, self.n_total - self.n_completed)


def summarize(result: dict) -> RunSummary:
    stats = result.get("stats") or {}
    summary = RunSummary(
        n_total=result.get("n_total_trials") or 0,
        n_completed=stats.get("n_completed_trials") or 0,
        n_running=stats.get("n_running_trials") or 0,
        n_pending=stats.get("n_pending_trials") or 0,
        n_cancelled=stats.get("n_cancelled_trials") or 0,
        finished=bool(result.get("finished_at")),
        started_at=result.get("started_at") or "",
        cost_usd=stats.get("cost_usd"),
        n_input_tokens=stats.get("n_input_tokens"),
        n_output_tokens=stats.get("n_output_tokens"),
    )
    for key, ev in (stats.get("evals") or {}).items():
        agent, sep, dataset = key.partition("__")
        item = EvalSummary(agent=agent, dataset=dataset if sep else "")
        metrics = ev.get("metrics") or []
        if metrics and isinstance(metrics[0], dict):
            item.reported_mean = metrics[0].get("mean")
        rewards = (ev.get("reward_stats") or {}).get("reward") or {}
        for raw, tasks in rewards.items():
            item.by_reward[float(raw)] = list(tasks)
        item.errored = {k: list(v) for k, v in
                        (ev.get("exception_stats") or {}).items()}
        # Harbor averages over graded trials AND errored ones, scoring an
        # error as 0. Derive both halves so the report can show its work.
        item.derived_numerator = sum(
            r * len(t) for r, t in item.by_reward.items())
        item.derived_denominator = sum(
            len(t) for t in item.by_reward.values()) + item.n_errored
        summary.evals.append(item)
    return summary


def _fmt_ratio(num: float, den: int) -> str:
    n = int(num) if float(num).is_integer() else num
    return f"{n}/{den}"


def render_report(summary: RunSummary) -> str:
    out: list[str] = []
    for ev in summary.evals:
        state = "COMPLETE" if summary.finished else "INTERRUPTED"
        title = f"{ev.agent} x {ev.dataset}" if ev.dataset else ev.agent
        out.append(f"  {title}   ({state})")
        out.append("")
        for reward in sorted(ev.by_reward, reverse=True):
            tasks = ev.by_reward[reward]
            names = ", ".join(tasks) if len(tasks) <= 3 else ""
            out.append(f"    scored {reward:<6.1f} {len(tasks):>3}  {names}")
        if ev.errored:
            for exc, tasks in ev.errored.items():
                out.append(f"    errored      {len(tasks):>3}  "
                           f"{exc}: {', '.join(tasks)}")
            out.append("                          "
                       "(errors count as 0 in the mean)")
        out.append("    " + "-" * 46)
        if ev.reported_mean is not None:
            line = f"    mean      {ev.reported_mean:<8g}"
            if ev.derived_denominator:
                line += f" = {_fmt_ratio(ev.derived_numerator, ev.derived_denominator)}"
            out.append(line)
            if ev.derived_denominator and not ev.reconciles:
                out.append(f"    NOTE: harbor reports {ev.reported_mean}, but the "
                           f"task buckets add up to "
                           f"{_fmt_ratio(ev.derived_numerator, ev.derived_denominator)}"
                           f" = {ev.derived_mean:.4g}. Trust result.json, not this.")
        out.append("")

    out.append(f"    trials     {summary.n_total} total in the dataset")
    out.append(f"    completed  {summary.n_completed}")
    if summary.n_running:
        out.append(f"    running    {summary.n_running}  (in flight at exit)")
    if summary.n_pending:
        out.append(f"    pending    {summary.n_pending}  (never started)")
    if summary.n_never_ran:
        out.append(f"    never ran  {summary.n_never_ran} of {summary.n_total}"
                   f" - this score covers only part of the benchmark")
    if not summary.finished:
        out.append("    finished_at is null: this run did not complete.")
    if summary.cost_usd is not None:
        out.append(f"    cost       ${summary.cost_usd:.2f}")
    if summary.n_input_tokens or summary.n_output_tokens:
        out.append(f"    tokens     in {summary.n_input_tokens or 0:,}  "
                   f"out {summary.n_output_tokens or 0:,}")
    return "\n".join(out)


def render_banner(dataset: str, agent: str, model: str | None, n_concurrent: int,
                  n_attempts: int, n_tasks: int | None, argv: list[str],
                  checks: list[Check], extra: list[str] | None = None) -> str:
    info = describe_agent(agent)
    out = ["", f"  HARNESS  {info.name}", f"           {info.summary}"]

    if not info.uses_llm:
        note = "(none - this harness calls no model)"
        if model:
            note = f"(-m {model} is ignored by {agent})"
        out.append(f"  MODEL    {note}")
    else:
        out.append(f"  MODEL    {model or 'NONE GIVEN - harbor will likely fail'}")

    out.append(f"  DATASET  {dataset}")
    tasks = "not cached yet - harbor will download" if n_tasks is None else n_tasks
    # -i / -x / -t / -l narrow the run, so the dataset size is no longer the
    # number of trials. Say so rather than overstating the run.
    narrowed = {"-i", "--include-task-name", "-x", "--exclude-task-name",
                "-t", "--task", "-l", "--n-tasks"}
    if any(flag in narrowed for flag in (extra or [])):
        tasks = f"{tasks}, filtered"
    out.append(f"  TASKS    {tasks}   CONCURRENCY {n_concurrent}"
               f"   ATTEMPTS {n_attempts}")

    if not info.uses_llm:
        out.append("  COST     $0.00 - no LLM calls")
    elif model and model.startswith("ollama/"):
        out.append("  COST     $0.00 - local model via Ollama, no API calls")
    else:
        calls = f"{n_tasks * n_attempts} trials" if n_tasks else "one per trial"
        st = auth_status(agent, model) if model else None
        if st and st.ok and "subscription" in st.detail:
            billed = ", billed to subscription (no per-token charge)"
        else:
            var = key_var_for(model)
            billed = f", billed via {var}" if var else ""
        out.append(f"  COST     real LLM calls ({calls}){billed}")

    if checks:
        out.append("")
        for c in checks:
            out.append(f"  {'ok  ' if c.ok else 'FAIL'} {c.label}"
                       f"{'  ' + c.detail if c.detail else ''}")
    out += ["", "  " + " ".join(argv), ""]
    return "\n".join(out)


# ------------------------------------------------------------ overview / menu


def render_overview() -> str:
    return f"""
  tbrun - run a Harbor benchmark and say plainly what is being run.

  WHAT HARBOR ACTUALLY TAKES
    -d {{dataset}}   which tasks             default: {DEFAULT_DATASET}
    -a {{harness}}   the loop, tools and prompts. No brain of its own.
    -m {{model}}     the LLM that harness calls

    A benchmark score is always a {{harness}} x {{model}} pair, never a model
    alone. Omit -a and harbor silently uses `oracle`, which runs each task's
    own reference solution with no LLM at all - a setup check, not an agent.

  BENCHMARKS BESIDES TERMINAL-BENCH
    Terminal-Bench is the default, not the only option. For writing and
    refactoring Python:

      humanevalfix       repair a broken function - the cheapest real signal
      gso                make real Python repos faster, scored on speedup
      algotune           rewrite an algorithm faster, speedup-scored
      swebench-verified  the canonical Python repo bug-fix set

    `tbrun menu` option 5 lists all of them and downloads on selection;
    `tbrun start` has the same picker on the `d` key.

  COMMANDS
    tbrun start                    full-screen UI - browse tasks, pick a
                                   harness and model, run and watch jobs
    tbrun menu                     interactive - pick from a list
    tbrun run -a {{harness}} -m {{model}}
    tbrun report [job-dir]         explain a finished or interrupted run
    tbrun agents                   which harnesses you can name
    tbrun vf hub|pull|anatomy|install|tasks   Prime Intellect verifiers environments
    tbrun run --help               every flag

  EXAMPLES
    tbrun run -a oracle -n 2                     check your Docker setup ($0)
    tbrun run -a nop -y                          the score floor, sanity check
    tbrun run -a terminus-2 -m claude-haiku-4-5  a real reference harness
    tbrun run -a my_harness.adapter:MyAgent -m claude-haiku-4-5   yours
    tbrun report                                 decode the newest run

  Flags after the known ones pass straight through to harbor:
    tbrun run -a oracle --debug
"""


def render_datasets(current: str) -> str:
    """The catalog, numbered, with the current selection starred."""
    out = ["", "  BENCHMARKS  (* = selected; anything in the Harbor registry"
                " also works by name)", ""]
    for i, d in enumerate(dataset_catalog(), 1):
        cached = count_cached_tasks(d.name)
        state = f"{cached} ready" if cached else f"{d.tasks} to fetch"
        mark = "*" if d.name == current else " "
        index = f"[{i}]{mark}".ljust(6)
        out.append(f"  {index} {d.name:<34} {state:>12}")
        out.append(f"        {d.what}")
    out.append("")
    out.append("  Not listed? Type any Harbor dataset name at the prompt.")
    out.append("  A benchmark you have not downloaded is fetched on selection.")
    out.append("")
    return "\n".join(out)


def render_menu(dataset: str) -> str:
    return f"""
  BENCHMARK  {dataset}

  [0] Full-screen UI      tbrun start - browse, pick, run, watch
                          (press <d> in there to change benchmark)
  [1] Check my setup      oracle, no LLM, no cost, ~hours
  [2] Report on a run     decode the newest job in jobs/
  [3] Run a harness       pick a harness and model
  [4] List harnesses      what you can pass to -a
  [5] Switch benchmark    humanevalfix, gso, swebench-verified, ...
  [q] Quit
"""


def render_agents() -> str:
    out = ["", "  Harnesses that call NO model (-m is ignored):", ""]
    for name, desc in NO_MODEL_AGENTS.items():
        out.append(f"    {name:<16} {desc}")
    out += ["", "  Harnesses that call a model (-m required):", ""]
    for name, desc in KNOWN_AGENTS.items():
        out.append(f"    {name:<16} {desc}")
    out += [
        "",
        "  Harbor ships ~40; the rest work too, they just aren't described",
        "  here. `harbor run --help` lists every name.",
        "",
        "  Your own harness is an import path:",
        "",
        "    -a my_harness.adapter:MyAgent      module.path:ClassName",
        "",
    ]
    return "\n".join(out)


def _ask(prompt: str, default: str = "") -> str:
    suffix = f" [{default}]" if default else ""
    try:
        return input(f"  {prompt}{suffix}: ").strip() or default
    except (EOFError, KeyboardInterrupt):
        print()
        return ""


def ensure_downloaded(dataset: str) -> bool:
    """Fetch a dataset into the harbor cache if it is not there yet."""
    if count_cached_tasks(dataset) is not None:
        return True
    argv = download_argv(dataset)
    print(f"\n  {dataset} is not downloaded yet.")
    print(f"  $ {' '.join(argv)}\n")
    if subprocess.call(argv) != 0:
        print(f"  could not download {dataset}", file=sys.stderr)
        return False
    print(f"  {retarget_native(dataset).summary()}")
    return True


def choose_dataset(current: str) -> str:
    """Pick from the catalog, or type any Harbor dataset name."""
    catalog = dataset_catalog()
    print(render_datasets(current))
    choice = _ask("Benchmark (number or name)", current)
    if not choice:
        return current
    if choice.isdigit() and 1 <= int(choice) <= len(catalog):
        choice = catalog[int(choice) - 1].name
    if not ensure_downloaded(choice):
        return current
    return choice


def cmd_menu(args: argparse.Namespace) -> int:
    print(render_overview())
    dataset = args.dataset
    while True:
        print(render_menu(dataset))
        choice = _ask("Choose")
        if choice in ("q", "quit", ""):
            return 0
        if choice == "5":
            dataset = choose_dataset(dataset)
            continue
        if choice == "0":
            return cmd_start(argparse.Namespace(
                dataset=dataset, jobs_dir=args.jobs_dir, source="harbor"))
        if choice == "1":
            return cmd_run(argparse.Namespace(
                dataset=dataset, agent="oracle", model=None,
                n_concurrent=2, n_attempts=1, jobs_dir=args.jobs_dir,
                yes=False, extra=[]))
        if choice == "2":
            cmd_report(argparse.Namespace(target=None, jobs_dir=args.jobs_dir))
            continue
        if choice == "3":
            print(render_agents())
            agent = _ask("Harness (-a)", "terminus-2")
            if not agent:
                continue
            model = None
            if describe_agent(agent).uses_llm:
                model = _ask("Model (-m)", "claude-haiku-4-5")
            concurrent = _ask("Concurrent trials (-n)", "2")
            return cmd_run(argparse.Namespace(
                dataset=dataset, agent=agent, model=model,
                n_concurrent=int(concurrent or 2), n_attempts=1,
                jobs_dir=args.jobs_dir, yes=False, extra=[]))
        if choice == "4":
            print(render_agents())
            continue
        print(f"  not a choice: {choice}")


def cmd_native(args: argparse.Namespace) -> int:
    """Point a dataset's task images at the host architecture, or undo it."""
    res = retarget_native(args.dataset, args.extra, dry_run=args.dry_run,
                          revert=args.revert)
    if args.print_source:
        # For callers building their own harbor argv (tbtui): the directory
        # harbor must build from, or nothing when plain -d is correct.
        path = cached_dir(args.dataset) if res.local else None
        print(path or "", end="")
        return 0
    prefix = "would: " if args.dry_run else ""
    print(f"  {args.dataset}: {prefix}{res.reason}")
    return 0


def cmd_agents(args: argparse.Namespace) -> int:
    print(render_agents())
    return 0


def tbtui_paths() -> tuple[Path, Path]:
    tool_dir = Path(__file__).resolve().parent / "tbtui"
    return tool_dir, tool_dir / "target" / "release" / "tbtui"


def tbtui_needs_build(tool_dir: Path, binary: Path) -> bool:
    if not binary.exists():
        return True
    sources = list((tool_dir / "src").glob("*.rs")) + [tool_dir / "Cargo.toml"]
    return any(p.stat().st_mtime > binary.stat().st_mtime for p in sources)


def cmd_start(args: argparse.Namespace) -> int:
    """Launch the full-screen UI, building it on first run."""
    tool_dir, binary = tbtui_paths()
    if tbtui_needs_build(tool_dir, binary):
        if not shutil.which("cargo"):
            print("tbrun start needs the Rust toolchain once, to build its UI:",
                  file=sys.stderr)
            print("  brew install rustup && rustup-init   (or https://rustup.rs)",
                  file=sys.stderr)
            return 1
        print("  building the interface (first run only, ~15s)...")
        code = subprocess.call(["cargo", "build", "--release", "--quiet",
                                "--manifest-path", str(tool_dir / "Cargo.toml")])
        if code != 0:
            return code
    return subprocess.call([str(binary),
                            "--dataset", args.dataset,
                            "--jobs-dir", args.jobs_dir,
                            "--tbrun", str(Path(__file__).resolve()),
                            "--source", args.source])


# ---------------------------------------------------------------------- main


def newest_job_dir(jobs_dir: Path) -> Path | None:
    if not jobs_dir.is_dir():
        return None
    dirs = [p for p in jobs_dir.iterdir() if (p / "result.json").exists()]
    return max(dirs, key=lambda p: p.name) if dirs else None


def resolve_result(target: str | None, jobs_dir: str) -> Path | None:
    if target:
        path = Path(target)
        return path if path.is_file() else path / "result.json"
    found = newest_job_dir(Path(jobs_dir))
    return found / "result.json" if found else None


def cmd_report(args: argparse.Namespace) -> int:
    path = resolve_result(args.target, args.jobs_dir)
    if not path or not path.exists():
        print(f"no result.json found (looked in {args.target or args.jobs_dir})",
              file=sys.stderr)
        return 1
    print(f"\n  {path}\n")
    print(render_report(summarize(json.loads(path.read_text()))))
    print()
    return 0


def cmd_run(args: argparse.Namespace) -> int:
    # Downloading here rather than letting harbor do it mid-run is what makes
    # the image check below possible at all - and what lets the banner say how
    # many tasks the run has.
    if not ensure_downloaded(args.dataset):
        return 1
    native = retarget_native(args.dataset, args.extra)
    # Leave the well-trodden -d path only when the tasks now name an image
    # harbor's own copy of the dataset does not: they build from the edited
    # directory or not at all.
    local = cached_dir(args.dataset) if native.local else None
    argv = build_argv(args.dataset, args.agent, args.model, args.n_concurrent,
                      args.n_attempts, args.jobs_dir, args.extra, local)
    checks = probe_tools() + preflight(args.agent, args.model)
    checks.append(native_check(native))
    n_tasks = count_cached_tasks(args.dataset)
    print(render_banner(args.dataset, args.agent, args.model, args.n_concurrent,
                        args.n_attempts, n_tasks, argv, checks, args.extra))

    if not args.yes:
        if any(not c.ok for c in checks):
            print("  Some checks failed - the run will probably not work.")
        try:
            if input("  Proceed? [y/N] ").strip().lower() not in ("y", "yes"):
                return 1
        except (EOFError, KeyboardInterrupt):
            print()
            return 1

    before = newest_job_dir(Path(args.jobs_dir))
    print()
    try:
        code = subprocess.call(
            argv, env={**os.environ, **launch_env(args.agent)})
    except KeyboardInterrupt:
        print("\n  interrupted - harbor is shutting down\n")
        code = 130
    except FileNotFoundError:
        print("harbor is not on PATH (uv tool install harbor)", file=sys.stderr)
        return 127

    after = newest_job_dir(Path(args.jobs_dir))
    if after and after != before:
        print()
        cmd_report(argparse.Namespace(target=str(after), jobs_dir=args.jobs_dir))
    return code


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="tbrun", description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd")

    run = sub.add_parser("run", help="run a harbor job, explained")
    run.add_argument("-d", "--dataset", default=DEFAULT_DATASET)
    run.add_argument("-a", "--agent", default="oracle",
                     help="the harness (default: oracle - no LLM)")
    run.add_argument("-m", "--model", default=None)
    run.add_argument("-n", "--n-concurrent", type=int, default=2)
    run.add_argument("-k", "--n-attempts", type=int, default=1)
    run.add_argument("-o", "--jobs-dir", default=DEFAULT_JOBS_DIR)
    run.add_argument("-y", "--yes", action="store_true", help="skip the prompt")
    # Anything tbrun does not recognise is collected by parse_known_args below
    # and forwarded verbatim, so `-i task` and `-l 20` keep flag and value
    # together. A positional nargs="*" would split them.
    run.set_defaults(func=cmd_run, extra=[])

    rep = sub.add_parser("report", help="explain a finished or interrupted job")
    rep.add_argument("target", nargs="?", help="job dir or result.json")
    rep.add_argument("-o", "--jobs-dir", default=DEFAULT_JOBS_DIR)
    rep.set_defaults(func=cmd_report)

    start = sub.add_parser("start", help="full-screen UI - browse, pick, run")
    start.add_argument("-d", "--dataset", default=DEFAULT_DATASET)
    start.add_argument("-o", "--jobs-dir", default=DEFAULT_JOBS_DIR)
    start.add_argument("--source", choices=["harbor", "verifiers"], default="harbor",
                       help="what to browse first (press s in the UI to switch)")
    start.set_defaults(func=cmd_start)

    menu = sub.add_parser("menu", help="interactive - pick from a list")
    menu.add_argument("-d", "--dataset", default=DEFAULT_DATASET)
    menu.add_argument("-o", "--jobs-dir", default=DEFAULT_JOBS_DIR)
    menu.set_defaults(func=cmd_menu)

    agents = sub.add_parser("agents", help="which harnesses you can name")
    agents.set_defaults(func=cmd_agents)

    native = sub.add_parser(
        "native", help="use images built for this machine's architecture")
    native.add_argument("dataset", nargs="?", default=DEFAULT_DATASET)
    native.add_argument("--dry-run", action="store_true",
                        help="say what would change, write nothing")
    native.add_argument("--revert", action="store_true",
                        help="put the images back to amd64")
    native.add_argument("--print-source", action="store_true",
                        help="print the dir harbor must build from, if any")
    native.set_defaults(func=cmd_native, extra=[])

    # `tbrun run` promises that flags it does not know pass straight through
    # to harbor, which parse_args() would reject outright.
    args, unknown = parser.parse_known_args(argv)
    if hasattr(args, "extra"):
        args.extra = list(args.extra) + unknown
    elif unknown:
        parser.error(f"unrecognized arguments: {' '.join(unknown)}")
    return args


def main() -> int:
    if sys.argv[1:2] == ["vf"]:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import tbvf
        return tbvf.main(sys.argv[2:])
    args = parse_args()
    if not args.cmd:
        print(render_overview())
        return 0
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
