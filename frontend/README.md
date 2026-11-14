# MX Origin frontend

MX Origin's Svelte 5/TypeScript frontend is part of the same product as its Rust
backend. **Target: 1.0.0, private development, unreleased.** Node.js 24+ is a
build/test dependency, not a production application server.

## Current limits

The workspace UI is inherited from original MX. Origin branding, browser-session
keys and package metadata are separate. Direct N1 LINK integration is not yet
connected to the workspace APIs; normal backend startup is deliberately blocked.
Do not run an original MX backend or production database as an Origin test.

The tracked `dist/` directory is preserved original-MX release history, **not a
rebuilt or qualified Origin bundle**. Never use it as evidence of Origin readiness.

## Build and check

Verify that the designated HDD is mounted first. Put dependency installation,
npm cache, unit-test caches, build output, browser profiles and temporary files
there. The canonical checkout remains the source of truth. See
[development instructions](../docs/development.md).

With `node_modules` provisioned on the HDD and the environment paths set:

```bash
npm run check:release
npm run check
npm test
MX_ORIGIN_DIST_DIR=/path/on/mounted-hdd/origin-dist npm run build
```

Use an absolute `MX_ORIGIN_DIST_DIR`; both Vite and the built-asset verifier use
it. `MX_TEST_CACHE_DIR`, `npm_config_cache` and `TMPDIR` must also point to the
task's private HDD directories. Do not run dependency or browser downloads with
unconfigured defaults on the source disk.

The Vite proxy's provisional default is `https://127.0.0.1:21011`, independently
overridable with `MX_BACKEND_ORIGIN`. A successful UI build does not enable the
backend or prove native storage, browser interaction, Office fidelity, calls,
notifications or 100-user workload behavior.

## Inherited behavior and verification

Keep record permissions, optimistic editing, configured branding, accessibility,
Drive history/shares, Collaboration, Office and call handling intact. Existing
unit tests remain regression checks; inherited HTTP-storage integration fixtures
are not evidence that Origin works with LINK.

Actual browser and native-backed workspace tests remain required once the file
APIs are integrated. See [status](../docs/origin-status.md) and
[release qualification gates](../docs/origin-qualification.md). No RC.1 release
or public repository visibility is authorized by a build or a passing subtest.
