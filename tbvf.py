#!/usr/bin/env python3
"""tbvf - browse Prime Intellect verifiers environments. Entry for `tbrun vf`."""

from __future__ import annotations

import argparse
import ast
import fcntl
import hashlib
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

_PART = re.compile(r"[A-Za-z0-9._-]+")


@dataclass(frozen=True)
class EnvId:
    owner: str
    name: str
    version: str | None

    @property
    def slug(self) -> str:
        return f"{self.owner}/{self.name}"

    def dirname(self, version: str) -> str:
        return f"{self.owner}__{self.name}@{version}"


def _valid(part: str) -> bool:
    return bool(_PART.fullmatch(part)) and part not in (".", "..")


def parse_env_id(text: str) -> EnvId:
    slug, at, version = text.partition("@")
    parts = slug.split("/")
    if len(parts) != 2 or not all(_valid(p) for p in parts) \
            or (at and not _valid(version)):
        raise ValueError(f"not an environment id (owner/name[@version]): {text!r}")
    return EnvId(parts[0], parts[1], version if at else None)


def cache_root() -> Path:
    override = os.environ.get("BENCHTOP_VF_CACHE")
    if override:
        return Path(override)
    return Path.home() / ".cache" / "benchtop" / "vf"


def env_dir(env: EnvId, version: str) -> Path:
    return cache_root() / "envs" / env.dirname(version)


def find_env_dir(env: EnvId) -> Path | None:
    if env.version is not None:
        path = env_dir(env, env.version)
        return path if (path / "src").is_dir() else None
    envs = cache_root() / "envs"
    if not envs.is_dir():
        return None
    found = [p for p in envs.glob(f"{env.owner}__{env.name}@*") if (p / "src").is_dir()]
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


def dir_version(path: Path) -> str:
    return path.name.rpartition("@")[2]


def tool_check(names: tuple[str, ...] = ("prime", "uv")) -> str | None:
    for name in names:
        if shutil.which(name) is None:
            return f"{name} is not on PATH (uv tool install {name})"
    return None


HUB_TTL_S = 3600


def hub_argv(search: str | None, tag: str | None, sort: str, page: int,
             per_page: int = 50) -> list[str]:
    argv = ["prime", "--plain", "env", "list", "--output", "json",
            "-n", str(per_page), "-p", str(page), "--sort", sort,
            "--order", "asc" if sort == "name" else "desc"]
    if search:
        argv += ["-s", search]
    if tag:
        argv += ["-t", tag]
    return argv


def _flags(env_id: str) -> tuple[bool, bool]:
    try:
        found = find_env_dir(parse_env_id(env_id))
    except ValueError:
        return False, False
    if found is None:
        return False, False
    return (found / "src").is_dir(), (found / "venv").is_dir()


def _clean_value(value):
    if isinstance(value, str):
        return _clean(value)
    if isinstance(value, list):
        return [_clean_value(v) for v in value]
    return value


def hub_rows(payload: dict) -> dict:
    rows = []
    for row in payload.get("environments") or []:
        env_id = _clean_value(row.get("environment", ""))
        tags = _clean_value(row.get("tags") or [])
        pulled, installed = _flags(env_id)
        rows.append({
            "id": env_id,
            "description": _clean_value(row.get("description") or ""),
            "version": _clean_value(row.get("version")),
            "stars": row.get("stars") or 0,
            "updated": _clean_value(row.get("updated_at")),
            "tags": tags,
            "generation": "v1" if "v1" in tags else "legacy",
            "pulled": pulled,
            "installed": installed,
        })
    return {"total": payload.get("total", len(rows)),
            "page": payload.get("page", 1),
            "per_page": payload.get("per_page", len(rows)),
            "environments": rows}


def hub(search, tag, sort, page, *, run=subprocess.run, now=time.time):
    argv = hub_argv(search, tag, sort, page)
    key = hashlib.sha1("\0".join(argv).encode()).hexdigest()[:16]
    path = cache_root() / "hub" / f"{key}.json"
    cached = None
    try:
        cached = json.loads(path.read_text())
        cached["payload"], cached["fetched_at"]
    except (OSError, ValueError, KeyError, TypeError):
        cached = None
    if cached is not None:
        age = int(now() - cached["fetched_at"])
        if 0 <= age < HUB_TTL_S:
            return {**hub_rows(cached["payload"]), "cached_age_s": age}, None
    error = None
    try:
        proc = run(argv, capture_output=True, text=True, timeout=30)
        if proc.returncode != 0:
            error = f"prime exited {proc.returncode}: {_clean((proc.stderr or '').strip())}"
        else:
            try:
                payload = json.loads(proc.stdout)
                if not isinstance(payload, dict):
                    raise ValueError("not an object")
            except ValueError:
                error = "prime did not return JSON"
    except subprocess.TimeoutExpired:
        error = "prime timed out after 30 s"
    except OSError as exc:
        error = f"could not run prime: {exc}"
    if error is None:
        _write_cache(path, {"fetched_at": now(), "payload": payload})
        return {**hub_rows(payload), "cached_age_s": None}, None
    if cached is not None:
        return {**hub_rows(cached["payload"]),
                "cached_age_s": max(0, int(now() - cached["fetched_at"]))}, error
    return {**hub_rows({}), "page": page, "cached_age_s": None}, error


def cmd_hub(args: argparse.Namespace) -> int:
    problem = tool_check(("prime",))
    if problem:
        print(problem, file=sys.stderr)
        return 1
    shown = "$ " + " ".join(hub_argv(args.search, args.tag, args.sort, args.page))
    print(shown, file=sys.stderr if args.json else sys.stdout)
    payload, error = hub(args.search, args.tag, args.sort, args.page)
    if args.json:
        print(json.dumps({**payload, "error": error}))
        return 0
    if error:
        print(f"error: {_clean(error)}")
    if payload["cached_age_s"] is not None:
        print(f"(cached {payload['cached_age_s']} s ago)")
    for r in payload["environments"]:
        print(f"★ {r['stars']:>4}  {r['id']}  {r['version'] or '-'}  {r['generation']}")
        if r["description"]:
            print(f"      {r['description']}")
    return 0 if not error else 1


def pull_argv(env: EnvId, target: Path) -> list[str]:
    argv = ["prime", "--plain", "env", "pull", env.slug, "-t", str(target)]
    return argv + (["-v", env.version] if env.version else [])


_VERSION = re.compile(r"[A-Za-z0-9._-]+")
_LOWER_BOUND = re.compile(r"(>=|==|~=|>)\s*(\d+)\.(\d+)")


_STRING = re.compile(r'"((?:[^"\\]|\\.)*)"|\'([^\']*)\'')


def _strip_comment(line: str) -> str:
    quote = None
    for i, ch in enumerate(line):
        if quote:
            if ch == quote:
                quote = None
        elif ch in "\"'":
            quote = ch
        elif ch == "#":
            return line[:i]
    return line


def _strings(text: str) -> list[str]:
    return [m[1] if m[1] is not None else m[2] for m in _STRING.finditer(text)]


def _project_table(text: str) -> dict:
    out: dict = {}
    in_project = False
    pending: tuple[str, str] | None = None
    for raw in text.splitlines():
        line = _strip_comment(raw).strip()
        if pending:
            key, body = pending
            body += " " + line
            if "]" in _STRING.sub("", line):
                out[key] = _strings(body)
                pending = None
            else:
                pending = (key, body)
            continue
        if not line:
            continue
        if line.startswith("["):
            if in_project:
                break
            in_project = line == "[project]"
            continue
        if not in_project or "=" not in line:
            continue
        key, _, value = (p.strip() for p in line.partition("="))
        if key in ("name", "version", "description"):
            found = _strings(value)
            if value[:1] in "\"'" and found:
                out[key] = found[0]
        elif key in ("tags", "dependencies") and value.startswith("["):
            if "]" in _STRING.sub("", value):
                out[key] = _strings(value)
            else:
                pending = (key, value)
    return out


def project_meta(src: Path) -> dict:
    meta = {"name": "", "version": "unknown", "description": "", "tags": [],
            "verifiers_req": None}
    try:
        text = (src / "pyproject.toml").read_text()
        try:
            import tomllib
        except ImportError:
            project = _project_table(text)
        else:
            project = tomllib.loads(text).get("project")
    except (OSError, ValueError):
        return meta
    if not isinstance(project, dict):
        return meta
    for key in ("name", "description"):
        if isinstance(project.get(key), str):
            meta[key] = project[key]
    version = project.get("version")
    if isinstance(version, str) and _VERSION.fullmatch(version) \
            and version not in (".", ".."):
        meta["version"] = version
    tags = project.get("tags")
    if isinstance(tags, list):
        meta["tags"] = [t for t in tags if isinstance(t, str)]
    deps = project.get("dependencies")
    for dep in deps if isinstance(deps, list) else []:
        if isinstance(dep, str) and re.split(r"[\[<>=~! ;]", dep.strip(), maxsplit=1)[0].lower() == "verifiers":
            meta["verifiers_req"] = dep.strip()
            break
    return meta


def generation(meta: dict) -> str:
    found = _LOWER_BOUND.search(meta.get("verifiers_req") or "")
    if found:
        return "v1" if (int(found[2]), int(found[3])) >= (0, 3) else "legacy"
    return "v1" if "v1" in meta.get("tags", []) else "legacy"


def pull(env: EnvId, *, run=subprocess.run) -> tuple[Path | None, str | None]:
    envs = cache_root() / "envs"
    incoming = envs / f".incoming-{os.getpid()}"
    shutil.rmtree(incoming, ignore_errors=True)
    try:
        envs.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        return None, f"could not create {envs}: {exc}"
    argv = pull_argv(env, incoming)
    print("$ " + shlex.join(argv), file=sys.stderr)
    try:
        try:
            proc = run(argv, capture_output=True, text=True, timeout=300)
        except subprocess.TimeoutExpired:
            return None, "prime timed out after 300 s"
        except OSError as exc:
            return None, f"could not run prime: {exc}"
        if proc.returncode != 0:
            return None, _last_line(proc.stderr, f"prime exited {proc.returncode}")
        found = project_meta(incoming)["version"]
        if env.version is not None and found != env.version:
            print(f"note: asked for {env.version}, its pyproject.toml says {found};"
                  f" keeping it as {env.version}", file=sys.stderr)
        target = env_dir(env, env.version or found)
        if not (target / "src").exists():
            try:
                target.mkdir(parents=True, exist_ok=True)
                incoming.rename(target / "src")
            except OSError as exc:
                return None, f"could not store the pull in {target}: {exc}"
        return target, None
    finally:
        shutil.rmtree(incoming, ignore_errors=True)


def resolve_env(text: str | None, *, force_pull: bool = False,
                tools: tuple[str, ...] = ("prime",),
                always_check: bool = False) -> tuple[EnvId, Path] | None:
    try:
        env = parse_env_id(text or "")
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return None
    path = None if force_pull else find_env_dir(env)
    if path is None or always_check:
        problem = tool_check(tools)
        if problem:
            print(problem, file=sys.stderr)
            return None
    if path is None:
        path, error = pull(env)
        if error:
            print(f"error: {error}", file=sys.stderr)
            return None
    return env, path


def cmd_pull(args: argparse.Namespace) -> int:
    found = resolve_env(args.env, force_pull=True)
    if found is None:
        return 1
    env, path = found
    meta = project_meta(path / "src")
    print(_clean(f"pulled {env.slug}@{dir_version(path)} -> {path}\n"
                 f"generation: {generation(meta)} ({meta['verifiers_req']})"))
    return 0


MAX_SCAN_BYTES = 1_000_000
_KIND_ORDER = ["taskset", "task", "data", "config", "env", "harness", "entry",
               "reward", "metric", "stop", "tools", "validate", "load"]
_BASE_KINDS = {"Taskset": "taskset", "Task": "task", "TaskData": "data",
               "TasksetConfig": "config", "TaskConfig": "config",
               "Harness": "harness", "Env": "env", "SingleAgentEnv": "env"}


def _last(node: ast.AST) -> str | None:
    while True:
        if isinstance(node, ast.Subscript):
            node = node.value
        elif isinstance(node, ast.Call):
            node = node.func
        elif isinstance(node, ast.Attribute):
            return node.attr
        elif isinstance(node, ast.Name):
            return node.id
        else:
            return None


def _callee(node: ast.AST) -> str | None:
    if isinstance(node, ast.Attribute):
        return node.attr
    return node.id if isinstance(node, ast.Name) else None


def _number(node: ast.AST | None) -> float | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, (int, float)) \
            and not isinstance(node.value, bool):
        try:
            return float(node.value)
        except OverflowError:
            return None
    return None


def _scan_files(src: Path):
    for root, dirs, files in os.walk(src, followlinks=False):
        dirs[:] = sorted(d for d in dirs
                         if not d.startswith(".") and not os.path.islink(os.path.join(root, d)))
        for name in sorted(files):
            if not name.endswith(".py") or name.startswith("."):
                continue
            path = Path(root) / name
            try:
                st = os.lstat(path)
            except OSError:
                continue
            if stat.S_ISREG(st.st_mode) and st.st_size <= MAX_SCAN_BYTES:
                yield path


def _file_rows(tree: ast.AST, rel: str) -> tuple[list[dict], list[str]]:
    rows: list[dict] = []

    def add(kind, name, line, detail=""):
        rows.append({"kind": kind, "name": name, "detail": detail,
                     "file": rel, "line": line})

    funcs = {n.name: n for n in ast.walk(tree)
             if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
    for node in ast.walk(tree):
        if isinstance(node, ast.ClassDef):
            bases = [_last(b) for b in node.bases]
            kind = next((k for b, k in _BASE_KINDS.items() if b in bases), None)
            if not kind:
                continue
            add(kind, node.name, node.lineno)
            for fn in node.body:
                if not isinstance(fn, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                if kind == "task":
                    for dec in fn.decorator_list:
                        dname = _last(dec)
                        if dname == "reward":
                            weight = 1.0
                            if isinstance(dec, ast.Call):
                                kw = next((k for k in dec.keywords if k.arg == "weight"), None)
                                if kw is not None:
                                    weight = _number(kw.value)
                            add("reward", fn.name, dec.lineno,
                                f"weight {weight}" if weight is not None else "weight ?")
                        elif dname in ("metric", "stop"):
                            add(dname, fn.name, dec.lineno)
                    if fn.name == "toolsets":
                        add("tools", "toolsets()", fn.lineno)
                    if fn.name == "validate":
                        add("validate", "validate()", fn.lineno)
                if kind == "taskset" and fn.name == "load":
                    add("load", "load()", fn.lineno)
        elif isinstance(node, ast.Call) and _callee(node.func) == "Rubric":
            kws = {k.arg: k.value for k in node.keywords}
            names = kws.get("funcs")
            if not (isinstance(names, ast.List) and all(isinstance(e, ast.Name) for e in names.elts)):
                continue
            weights = kws.get("weights")
            nums = [_number(e) for e in weights.elts] if isinstance(weights, ast.List) else []
            if len(nums) != len(names.elts) or None in nums:
                nums = [1.0] * len(names.elts)
            for elt, weight in zip(names.elts, nums):
                fn = funcs.get(elt.id)
                add("reward", elt.id, fn.lineno if fn else node.lineno, f"weight {weight}")
    for node in getattr(tree, "body", []):
        if isinstance(node, ast.FunctionDef) and node.name == "load_environment":
            add("entry", "load_environment()", node.lineno)
            for sub in ast.walk(node):
                if isinstance(sub, ast.Return) and isinstance(sub.value, ast.Call):
                    callee = _last(sub.value.func)
                    if callee:
                        add("env", callee, sub.lineno)
    exports: list[str] = []
    for node in getattr(tree, "body", []):
        if isinstance(node, ast.Assign) and isinstance(node.value, (ast.List, ast.Tuple)) \
                and any(isinstance(t, ast.Name) and t.id == "__all__" for t in node.targets):
            exports += [e.value for e in node.value.elts
                        if isinstance(e, ast.Constant) and isinstance(e.value, str)]
    return rows, exports


def anatomy(src: Path) -> dict:
    meta = project_meta(src)
    rows: list[dict] = []
    exports: list[str] = []
    skipped: list[str] = []
    for path in _scan_files(src):
        rel = path.relative_to(src).as_posix()
        try:
            file_rows, file_exports = _file_rows(ast.parse(path.read_bytes()), rel)
        except (SyntaxError, ValueError, OSError, RecursionError, MemoryError,
                OverflowError):
            skipped.append(rel)
            continue
        rows += file_rows
        exports += file_exports
    rows.sort(key=lambda r: (_KIND_ORDER.index(r["kind"]), r["file"], r["line"]))
    return {"id_hint": meta["name"], "version": meta["version"],
            "generation": generation(meta), "verifiers_req": meta["verifiers_req"],
            "exports": exports, "rows": rows, "skipped": skipped}


def write_anatomy(env_dir: Path) -> dict:
    result = {**anatomy(env_dir / "src"), "version": dir_version(env_dir)}
    (env_dir / "anatomy.json").write_text(json.dumps(result, indent=2))
    return result


def format_anatomy(result: dict) -> str:
    lines = [f"{result['id_hint']} {result['version']}  {result['generation']}"
             f" ({result['verifiers_req']})"]
    cells = [(r["kind"], r["name"] + (f" ({r['detail']})" if r["detail"] else ""),
              f"{r['file']}:{r['line']}") for r in result["rows"]]
    kw = max((len(c[0]) for c in cells), default=0)
    nw = max((len(c[1]) for c in cells), default=0)
    lines += [f"{k:<{kw}}  {n:<{nw}}  {loc}" for k, n, loc in cells]
    if result["skipped"]:
        lines.append("skipped: " + ", ".join(result["skipped"]))
    return _clean("\n".join(lines))


def cmd_anatomy(args: argparse.Namespace) -> int:
    found = resolve_env(args.env)
    if found is None:
        return 1
    result = write_anatomy(found[1])
    print(json.dumps(result, indent=2) if args.json else format_anatomy(result))
    return 0


CONSENT_TEXT = ("Installing runs this environment's Python code on this Mac.\n"
                "You can read all of it first:  tbrun vf anatomy {slug}   or the files tab in tbrun start.")
NO_CONSENT = "no consent recorded for this environment"
PROBE = Path(__file__).resolve().parent / "vf_probe.py"
PROBE_TIMEOUT_S = 120
MAX_DATA_CHARS = 4000
SUMMARY_CHARS = 120


_CONTROL = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]|[\x00-\x08\x0a-\x1f\x7f]")
_UNSAFE = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]|[\x00-\x08\x0b-\x1f\x7f-\x9f]")


def _clean(text: str) -> str:
    """Drop terminal control characters and escape sequences; keep \\n and \\t."""
    return _UNSAFE.sub("", text)


def _last_line(text: str | None, fallback: str) -> str:
    lines = [c for c in (_CONTROL.sub("", ln).strip() for ln in (text or "").splitlines()) if c]
    return lines[-1] if lines else fallback


def has_consent(env_dir: Path) -> bool:
    return (env_dir / "consented").exists()


def give_consent(env_dir: Path) -> None:
    (env_dir / "consented").write_text("")


def ensure_consent(env_dir: Path, slug: str, yes: bool, *,
                   ask=input, out=None) -> bool:
    if has_consent(env_dir):
        return True
    if not yes:
        if not sys.stdin.isatty():
            return False
        print(f"install {slug}\n" + CONSENT_TEXT.format(slug=slug), file=out or sys.stderr)
        try:
            answer = ask("Install? [y/N] ")
        except EOFError:
            return False
        if answer.strip().lower() not in ("y", "yes"):
            return False
    give_consent(env_dir)
    return True


def install_argv(env_dir: Path) -> list[list[str]]:
    venv = env_dir / "venv"
    return [["uv", "venv", "--python", "3.12", str(venv)],
            ["uv", "pip", "install", "--python", str(venv / "bin" / "python"),
             "-e", str(env_dir / "src")]]


def install(env_dir: Path, *, run=subprocess.run) -> str | None:
    if not has_consent(env_dir):
        return NO_CONSENT
    with open(env_dir / ".install.lock", "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("waiting for another install of this environment ...", file=sys.stderr)
            fcntl.flock(lock, fcntl.LOCK_EX)
        return _install_locked(env_dir, run)


def _install_locked(env_dir: Path, run) -> str | None:
    venv = env_dir / "venv"
    if (venv / "bin" / "python").exists() and (venv / ".installed").exists():
        return None
    shutil.rmtree(venv, ignore_errors=True)
    for argv in install_argv(env_dir):
        print("$ " + shlex.join(argv), file=sys.stderr)
        try:
            proc = run(argv, capture_output=True, text=True, timeout=1800)
        except (subprocess.TimeoutExpired, OSError) as exc:
            error = f"could not run {argv[0]}: {exc}"
        else:
            if proc.returncode == 0:
                continue
            error = _last_line(proc.stderr, f"{argv[0]} exited {proc.returncode}")
        shutil.rmtree(venv, ignore_errors=True)
        return error
    (venv / ".installed").write_text("")
    return None


def tasks_argv(env_dir: Path, taskset_id: str, limit: int) -> list[str]:
    return [str(env_dir / "venv" / "bin" / "python"), "-I", str(PROBE),
            "tasks", "--limit", str(limit), "--", taskset_id]


def _cut(value, depth=0):
    if depth > 100:
        raise ValueError("data nested too deeply")
    if isinstance(value, str) and len(value) > MAX_DATA_CHARS:
        return value[:MAX_DATA_CHARS] + f"… (+{len(value) - MAX_DATA_CHARS} chars)"
    if isinstance(value, dict):
        return {k: _cut(v, depth + 1) for k, v in value.items()}
    if isinstance(value, list):
        return [_cut(v, depth + 1) for v in value]
    return value


def _task_row(row: dict) -> dict:
    if not isinstance(row, dict):
        raise ValueError("row is not an object")
    for field in ("prompt", "system_prompt", "name", "key"):
        if not isinstance(row.get(field), (str, type(None))):
            raise ValueError(f"{field} is not a string")
    idx = row.get("idx")
    if isinstance(idx, bool) or not isinstance(idx, (int, type(None))):
        raise ValueError("idx is not an integer")
    if not isinstance(row.get("data"), dict):
        raise ValueError("data is not an object")
    prompt = row["prompt"]
    name = row["name"]
    summary = name or " ".join((prompt or "").split())[:SUMMARY_CHARS]
    shown = {"prompt", "system_prompt", "idx", "name"}
    data = {k: _cut(v) for k, v in row["data"].items() if k not in shown}
    return {"idx": idx, "key": row["key"], "name": name,
            "summary": summary, "prompt": prompt,
            "system_prompt": row["system_prompt"], "data": data}


def _reject_constant(name: str):
    raise ValueError(f"non-finite number {name}")


def _load_json(text: str):
    return json.loads(text, parse_constant=_reject_constant)


def _valid_cache(cached, limit: int):
    if not isinstance(cached, dict) or cached.get("limit") != limit:
        return None
    rows, truncated = cached.get("tasks"), cached.get("truncated")
    if (not isinstance(rows, list) or len(rows) > limit or not isinstance(truncated, bool)
            or cached.get("error") is not None
            or not isinstance(cached.get("env"), str)):
        return None
    try:
        for row in rows:
            _task_row(row)
    except (ValueError, RecursionError):
        return None
    return cached


def _write_cache(cache: Path, result: dict) -> None:
    tmp = cache.with_name(f".{cache.name}.{os.getpid()}")
    try:
        cache.parent.mkdir(parents=True, exist_ok=True)
        tmp.write_text(json.dumps(result, indent=2, allow_nan=False))
        os.replace(tmp, cache)
    except (OSError, ValueError):
        try:
            tmp.unlink()
        except OSError:
            pass


def tasks(env_dir: Path, limit: int = 200, *, refresh: bool = False,
          run=subprocess.run) -> dict:
    meta = project_meta(env_dir / "src")
    label = f"{env_dir.name.replace('__', '/', 1)}"
    result = {"env": label, "limit": limit, "truncated": False, "error": None, "tasks": []}
    if generation(meta) == "legacy":
        result["error"] = "old API: tasks are read-only for now"
        return result
    if not has_consent(env_dir):
        result["error"] = NO_CONSENT
        return result
    cache = env_dir / "tasks.json"
    if cache.exists() and not refresh:
        try:
            cached = _valid_cache(json.loads(cache.read_text(), parse_constant=_reject_constant),
                                  limit)
        except (OSError, ValueError, RecursionError):
            cached = None
        if cached is not None:
            return cached
    argv = tasks_argv(env_dir, meta["name"], limit)
    print("$ " + shlex.join(argv), file=sys.stderr)
    try:
        proc = run(argv, capture_output=True, text=True, timeout=PROBE_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        result["error"] = f"timed out after {PROBE_TIMEOUT_S}s"
        return result
    except OSError as exc:
        result["error"] = f"could not run the probe: {_CONTROL.sub('', str(exc))}"
        return result
    if proc.returncode != 0:
        result["error"] = _last_line(proc.stderr, f"probe exited {proc.returncode}")
        return result
    try:
        payload = _load_json(proc.stdout)
        if not isinstance(payload["tasks"], list):
            raise ValueError("tasks is not a list")
        all_rows = [_task_row(r) for r in payload["tasks"]]
        if not isinstance(payload.get("truncated", False), bool):
            raise ValueError("truncated is not a boolean")
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
        result["error"] = "probe printed invalid output"
        return result
    result.update(tasks=all_rows[:limit],
                  truncated=payload.get("truncated", False) or len(all_rows) > limit)
    _write_cache(cache, result)
    return result


def _consent(path: Path, env: EnvId, yes: bool) -> bool:
    if ensure_consent(path, f"{env.slug}@{dir_version(path)}", yes):
        return True
    print("not installed: no consent (re-run with -y to agree)", file=sys.stderr)
    return False


def cmd_install(args: argparse.Namespace) -> int:
    found = resolve_env(args.env, tools=("prime", "uv"), always_check=True)
    if found is None or not _consent(found[1], found[0], args.yes):
        return 1
    error = install(found[1])
    if error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(f"installed -> {found[1] / 'venv'}")
    return 0


def format_tasks(result: dict) -> str:
    rows = result["tasks"]
    lines = [f"{r['idx']}  {r['summary']}" for r in rows]
    if rows and rows[0]["prompt"]:
        lines += [""] + ["    " + ln for ln in rows[0]["prompt"].splitlines()]
    suffix = " (more exist)" if result["truncated"] else ""
    lines.append(f"{len(rows)} tasks{suffix}")
    return _clean("\n".join(lines))


def cmd_tasks(args: argparse.Namespace) -> int:
    found = resolve_env(args.env, tools=("prime", "uv"), always_check=True)
    if found is None:
        return 1
    env, path = found
    legacy = generation(project_meta(path / "src")) == "legacy"
    if not legacy:
        if not _consent(path, env, args.yes):
            return 1
        error = install(path)
        if error:
            print(f"error: {error}", file=sys.stderr)
            return 1
    result = tasks(path, args.limit, refresh=args.refresh)
    if args.json:
        print(json.dumps(result, indent=2, allow_nan=False))
    elif result["error"]:
        print(f"error: {result['error']}", file=sys.stderr)
    else:
        print(format_tasks(result))
    return 1 if result["error"] and not legacy else 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="tbrun vf", description="Prime Intellect verifiers environments")
    sub = parser.add_subparsers(dest="vf_cmd", required=True)
    hub_p = sub.add_parser("hub", help="browse the environments hub")
    hub_p.add_argument("--search")
    hub_p.add_argument("--tag")
    hub_p.add_argument("--sort", default="stars",
                       choices=["stars", "name", "created_at", "updated_at"])
    hub_p.add_argument("--page", type=int, default=1)
    hub_p.add_argument("--json", action="store_true")
    hub_p.set_defaults(func=cmd_hub)
    for name, func, help_ in (
            ("pull", cmd_pull, "download an environment"),
            ("anatomy", cmd_anatomy, "show how an environment is built"),
            ("install", cmd_install, "install an environment's dependencies"),
            ("tasks", cmd_tasks, "list an environment's tasks")):
        p = sub.add_parser(name, help=help_)
        p.add_argument("env", nargs="?", help="owner/name[@version]")
        if name in ("anatomy", "tasks"):
            p.add_argument("--json", action="store_true")
        if name in ("install", "tasks"):
            p.add_argument("-y", "--yes", action="store_true")
        if name == "tasks":
            p.add_argument("--limit", type=int, default=200)
            p.add_argument("--refresh", action="store_true")
        p.set_defaults(func=func)
    return parser


def main(argv: list[str]) -> int:
    args = build_parser().parse_args(argv)
    return args.func(args)
