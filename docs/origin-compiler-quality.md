# Origin compiler and push quality gate

[Current status](origin-status.md) · [Qualification](origin-qualification.md)

The previous development checkpoint passed its tests while still emitting
compiler warnings. That is not an acceptable push gate. A passing test suite
does not make warnings acceptable or establish a complete backend migration.

`deploy/check_origin_quality.py` runs the locked **all-target** compiler check,
including the executable and tests. Any compiler warning, compiler error,
unsuccessful Cargo exit or missing successful build-completion record fails the
check. Compiler output is retained, not filtered out. Warning-suppression flags
are rejected. It does not replace integration, frontend, fault or deployment tests.

The warning cleanup removes obsolete SQLite HTTP implementations already
replaced by PostgreSQL handlers. Pure helpers and SQLite regression oracles that
the retained tests actually use are compiled only in tests. Unconnected native
storage code is **not** marked test-only or given blanket `allow` attributes to
make the runtime look finished. Drive cleanup now has a native implementation;
its replaced SQLite HTTP workers were removed after verification. The
[latest checkpoint](origin-native-workspace-verification.md) passes the
all-target gate with zero warnings/errors. Complete runtime and release gates
remain closed independently of this compiler result.

## Run on the designated build disk

Set external Cargo caches and temporary storage as described in
[development](development.md). No artifacts belong in the source checkout.

```bash
PYTHONDONTWRITEBYTECODE=1 python3 deploy/check_origin_quality.py \
  --artifacts /path/on/mounted-build-disk/origin-quality \
  --cargo /absolute/path/to/cargo
```

The JSON result includes counts, completion status, `passed` and the evidence
directory. A nonzero exit is a failed gate, even if Cargo itself returned zero.
Only an explicit external artifact directory is accepted; the program does not
default to the source checkout's `target` or the home-directory Cargo cache.

## Enforce before a push

For this private Origin checkout, the repository-local pre-push hook additionally
requires a committed, clean tree, including no untracked source. This prevents
verifying one local source state while pushing a different committed state.
Check for an existing custom hook before enabling it; do not replace another
operator's hook silently.

```bash
git config --local core.hooksPath .githooks
git config --local mxorigin.qualityArtifacts /path/on/mounted-build-disk/origin-quality
git config --local mxorigin.qualityCargo /absolute/path/to/cargo
```

Existing explicitly supplied external `CARGO_HOME` and `CARGO_TARGET_DIR` caches
may be reused. Without them the gate uses its explicit external artifact root.
The hook never commits, pushes, tags, releases, changes repository visibility or
activates a server. Do not bypass it to publish unfinished or warning-heavy work.
The ordinary Origin startup/release/qualification gates remain independent and
closed while the whole application migration is incomplete.
