#!/usr/bin/env python3
"""tbvf - browse Prime Intellect verifiers environments. Entry for `tbrun vf`."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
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
        return path if path.is_dir() else None
    envs = cache_root() / "envs"
    if not envs.is_dir():
        return None
    found = [p for p in envs.glob(f"{env.owner}__{env.name}@*") if p.is_dir()]
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


def tool_check(names: tuple[str, ...] = ("prime", "uv")) -> str | None:
    for name in names:
        if shutil.which(name) is None:
            return f"{name} is not on PATH (uv tool install {name})"
    return None


def _not_implemented(args: argparse.Namespace) -> int:
    print("not implemented")
    return 2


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


def hub_rows(payload: dict) -> dict:
    rows = []
    for row in payload.get("environments") or []:
        env_id = row.get("environment", "")
        tags = row.get("tags") or []
        pulled, installed = _flags(env_id)
        rows.append({
            "id": env_id,
            "description": row.get("description") or "",
            "version": row.get("version"),
            "stars": row.get("stars") or 0,
            "updated": row.get("updated_at"),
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
            error = f"prime exited {proc.returncode}: {(proc.stderr or '').strip()}"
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
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"fetched_at": now(), "payload": payload}))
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
        print(f"error: {error}")
    if payload["cached_age_s"] is not None:
        print(f"(cached {payload['cached_age_s']} s ago)")
    for r in payload["environments"]:
        print(f"★ {r['stars']:>4}  {r['id']}  {r['version'] or '-'}  {r['generation']}")
        if r["description"]:
            print(f"      {r['description']}")
    return 0 if not error else 1


def cmd_pull(args: argparse.Namespace) -> int:
    return _not_implemented(args)


def cmd_anatomy(args: argparse.Namespace) -> int:
    return _not_implemented(args)


def cmd_install(args: argparse.Namespace) -> int:
    return _not_implemented(args)


def cmd_tasks(args: argparse.Namespace) -> int:
    return _not_implemented(args)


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
        p.set_defaults(func=func)
    return parser


def main(argv: list[str]) -> int:
    args = build_parser().parse_args(argv)
    return args.func(args)
