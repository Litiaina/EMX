# MX Origin configuration

[Documentation](README.md) · [Status](origin-status.md)

**Development-only; normal runtime startup is held.**
Do not copy original MX configuration and expect a storage-engine conversion.

## Working CLI

- `--version`: built-in product/version; no configuration, database or N1 access.
- `--origin-status`: machine-readable implementation/release status; no writes.
- `--origin-storage-check NATIVE_URL FRAGMENT [CA_PEM]`: authenticated read-only
  N1 LINK ping and pool discovery.
- `--help`: supported commands and the development hold.

The native check obtains its secret from `N1_MX_ORIGIN_SECRET` in the process
environment. Provision it privately; never include it in command arguments,
screenshots, logs, Git or a public support report. The check does not load
`mx.env` or import the original MX secret.

Use verified `n1s://hostname:port` for network connections. The optional CA PEM
is process-local trust for that peer; it is not a key file. Wrong certificates
fail without insecure fallback. `n1://127.0.0.1:port` and `n1://[::1]:port`
are limited to isolated loopback testing.

## Runtime configuration still being integrated

Origin uses independent `mx-origin.config`, `mx-origin.env` and
`mx-origin-updates.json` names. Its database must be separate from original MX.
The inherited INI parser/template remains provisional while the direct native
transport/catalogue is connected. Its legacy HTTP settings are not a supported
Origin storage configuration.

Uploads, permissions, Office and business settings retain their inherited source
until tested through Origin. Final configuration documentation must name the
actual runtime keys and include startup validation/invalid-config tests before
the deployment gate opens. No runtime setting may silently select M1, HTTP NOA v1,
N1 Lite or insecure TLS as fallback.

