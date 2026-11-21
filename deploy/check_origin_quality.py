#!/usr/bin/env python3
"""Fail closed on compiler warnings. This is not full migration qualification."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def diagnostics(lines):
    warnings = errors = 0
    completed = False
    for line in lines:
        try:
            event = json.loads(line)
        except (ValueError, TypeError):
            continue
        if event.get("reason") == "compiler-message":
            level = event.get("message", {}).get("level")
            warnings += level == "warning"
            errors += level == "error"
        elif event.get("reason") == "build-finished":
            completed = event.get("success") is True
    return {"warnings": warnings, "errors": errors, "completed": completed}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifacts", required=True, type=Path,
                        help="Explicit external disk directory for logs, temporary data and builds")
    parser.add_argument("--cargo", default="cargo")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parent.parent
    artifacts = args.artifacts.resolve()
    if artifacts == repo or repo in artifacts.parents:
        parser.error("artifacts must be outside the source checkout")
    artifacts.mkdir(parents=True, exist_ok=True, mode=0o700)
    run = Path(tempfile.mkdtemp(prefix="compiler-quality-", dir=artifacts))
    scratch = run / "tmp"
    scratch.mkdir(mode=0o700)
    env = dict(os.environ, TMPDIR=str(scratch))
    # Existing explicitly supplied external caches may be reused, never the
    # default checkout target or home-directory dependency cache.
    env.setdefault("CARGO_HOME", str(artifacts / "cargo-home"))
    env.setdefault("CARGO_TARGET_DIR", str(artifacts / "target"))
    for key in ("CARGO_HOME", "CARGO_TARGET_DIR"):
        path = Path(env[key]).resolve()
        if path == repo or repo in path.parents:
            parser.error(f"{key} must be outside the source checkout")
    for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTDOCFLAGS"):
        if any(flag in env.get(key, "").replace("\x1f", " ").replace(" ", "")
               for flag in ("-A", "--allow", "--cap-lints")):
            parser.error("warning-suppressing compiler flags are not permitted")
    with (run / "compiler.jsonl").open("x", encoding="utf-8") as output, \
            (run / "cargo.log").open("x", encoding="utf-8") as stderr:
        result = subprocess.run(
            [args.cargo, "check", "--all-targets", "--locked", "--message-format=json"],
            cwd=repo, env=env, stdout=output, stderr=stderr, check=False,
        )
    with (run / "compiler.jsonl").open(encoding="utf-8") as output:
        status = diagnostics(output)
    passed = result.returncode == 0 and status["completed"] and not (
        status["warnings"] or status["errors"]
    )
    print(json.dumps(dict(status, passed=passed, evidence=str(run))))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
