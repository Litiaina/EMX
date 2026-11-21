# Files workspace verification

Local feature work, 18 November 2026. No release, production deployment or N1
source change follows from these results.

## Initial successful evidence

`real_postgres_file_browser_isolation_export_tickets_and_source_revocation`
passed in **13.13 seconds** using PostgreSQL 17, two DML-only pools/HTTP routers
in one Rust process and two native N1 owners. Twenty checksummed migrations were
applied. It checks:

- Default denial, own/accessible account overrides and policy revision conflicts.
- Module/account/field/creator authorization before folder grouping, search and
  paging; private conversation and sound rules.
- Current/historical Drive versions, inherited sharing and revocation.
- Query-bound cursors, cross-router tickets and actual native byte ranges.
- Complete ZIPs with exact extracted payloads, safe names, manifests and one-use
  archive tickets.
- All-or-nothing selection, read-pin rollback/release and no native allocation
  from browsing or export.

Retained DB: `origin_browser_227df42e15c941298dff9d096e765f87`.
Log: `browser-native-02.log`. Subsequent source changes require a fresh run;
historical success is not evidence for untested changes.

The final extended run (`browser-native-05.log`) passed in **16.41 seconds**,
retaining `origin_browser_ca95a110c2f645eea57a056e2310e37b`. It additionally
checks owner-outage errors (no partial ZIP and no leaked read pins), expiry,
account-auth revocation, asset revision/range binding, and rejection/rollback of
misleading administrator account overrides. Reviewed test executable SHA-256:
`1dbf444edec8f65a20c4ede2d74678fbdca2bb722635ed6e3ef6c1d7701ae506`.

Native inbox delivery regression passed with two pools and twelve competing
workers (`browser-notifications-regression-01.log`, **10.87 seconds**).
Native chat-file correctness, including deliberate publication rollback,
revocation and byte reads, passed (`browser-chat-regression-01.log`, **12.52
seconds**). That focused one-user case is not a hundred-user capacity pass.

**421 frontend tests / 68 files** passed. Svelte checking reported **zero errors
and zero warnings** after the initial component diagnostics were corrected.

A controlled Files-component scenario passed in Chromium and Firefox: folder
navigation, selection reset, browser download handoff, Escape/outside-click
previews, settings changes, visibility, focus restoration and light/dark layouts.
Narrow screens with enlarged text retained contained table scrolling.
Screenshots were inspected. This is controlled component evidence, not a full
running Origin app or browser-to-native security qualification.

Private HDD fixture:
`/mnt/HDD1TB001/mx-origin-tests/federation-20261115.ux8Qmf`.
Browser artifacts: `files-ui-vEouF4`. All generated data remained on the HDD.

The final UI run (`browser-ui-04.log`, `files-ui-mOpQYo`) also verified that
unsaved workspace policy edits cannot be discarded by saving an account
override, and that saving provides explicit feedback. Svelte checking remained
at zero errors/warnings (`browser-frontend-check-04.log`).

An optimized frontend bundle and its offline-asset integrity check succeeded
under `artifacts/browser-review-dist`; the bundler still reports the existing
large-chunk advisory. This is not a signed deployment package or release.

## Retained failures and limits

- `browser-native-01.log`: an empty first-page cursor was rejected. Fixed and
  rerun successfully.
- `browser-ui-01.log`: native browser download traffic escaped the controlled
  page-route fixture. The harness now blocks unmocked API fallthrough and handles
  those download navigations. The second run passed.
- Early Svelte checking found three warnings; fixed, with the clean result in
  `browser-frontend-check-02.log`.
- Backend compiler warnings remain in the wider unfinished port, including
  superseded handlers. The warning/push gate remains closed. A clean frontend
  check must not be called a warning-free backend build.

Native checks use the retained staged N1 binary, SHA-256
`b08686c7e392ae2fabe30632f56faaac306caddd4ac505fda2551952341eddc5`,
and Origin’s pinned public client checkpoint. They do not qualify or modify the
newest frozen N1 checkout. Both native owners and PostgreSQL share one HDD;
this is not physical redundancy or a storage performance comparison.

Remaining gates include complete runtime/migration integration, latest-N1
compatibility, populated full-app browser review, multi-process/load/fault
qualification, backups, installation and crash-pin recovery. Ordinary startup
and release remain held. SFTP/WebDAV are not implemented.

## Subsequent latest-engine checkpoint

The [22 November checkpoint](origin-native-workspace-verification.md) reruns the
Files native scenario against the rebuilt current N1 engine, with the broader
native regression and controlled Chromium/Firefox component scenario. The
all-target compiler gate now reports zero warnings/errors. Earlier warnings,
staged-engine identity and failures above describe their dated attempts; full
application integration, migration and release qualification remain held.
