#!/usr/bin/env python3
"""tbvf - browse Prime Intellect verifiers environments. Entry for `tbrun vf`."""

from __future__ import annotations

import argparse
import os
import re
import shutil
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


def cmd_hub(args: argparse.Namespace) -> int:
    return _not_implemented(args)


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
    sub.add_parser("hub", help="browse the environments hub").set_defaults(func=cmd_hub)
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
