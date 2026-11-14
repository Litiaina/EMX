# Pinned N1 public client

Source: `Litiaina/N1`, commit `81a6cf6e93b7cd8f973b8dfa073260bc43be057a`.
Only `link/`, `native_client/` and the Apache-2.0 license are exported from that
checkpoint. Their tracked files are unmodified. The small workspace manifest
alongside them is MX Origin's packaging glue, retaining the upstream versions.

This is the public NOA v2 client/contract, not N1's object engine or M1.
MX Origin has no dependency on the M1 service or database. Vendoring allows
reproducible builds without access to a private Git repository; dependency
upgrades require an explicit reviewed checkpoint and renewed qualification.
The selected N1 RC.2 source is unreleased. Its tests are not MX Origin tests.
