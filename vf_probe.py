#!/usr/bin/env python3
"""Lists a verifiers v1 taskset's tasks. Runs under the environment's own Python."""
from __future__ import annotations

import argparse
import itertools
import json
import sys
import traceback


def list_tasks(taskset_id: str, limit: int) -> dict:
    from verifiers.v1.utils import loaders

    cfg = loaders.taskset_config_type(taskset_id)(id=taskset_id)
    taskset = loaders.load_taskset(cfg)
    rows = []
    for i, task in enumerate(itertools.islice(iter(taskset), limit + 1)):
        d = task.data
        rows.append({
            "idx": d.idx if d.idx is not None else i,
            "key": task.key,
            "name": d.name,
            "prompt": d.prompt_text,
            "system_prompt": d.system_prompt,
            "data": d.model_dump(mode="json",
                                 exclude={"prompt", "system_prompt", "idx", "name"}),
        })
    return {"tasks": rows[:limit], "truncated": len(rows) > limit}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("tasks")
    p.add_argument("--limit", type=int, required=True)
    p.add_argument("taskset_id")
    args = parser.parse_args(argv)
    real_stdout = sys.stdout
    sys.stdout = sys.stderr
    try:
        result = list_tasks(args.taskset_id, args.limit)
    except BaseException:
        traceback.print_exc()
        return 1
    finally:
        sys.stdout = real_stdout
    print(json.dumps(result, default=str))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
