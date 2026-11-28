# Sync fixtures

Test cases for the merge rule in `docs/SYNC.md`, read by both the Mac tests
(`src-tauri/src/sync_merge.rs`, `shared_fixtures`) and the iPhone app's tests, so the two
implementations cannot drift.

Each file in `merge/` holds `local` and `remotes` (stamped fields, keyed `title`, `folder`,
`pinned`, `speakers.<channel>:<speaker>`, `transcript`) and the `expected` result of
`merge(local, remotes)`. Stamps are `{ "at": RFC 3339 UTC with milliseconds, "by": device id }`;
the newest `at` wins and a tie goes to the greater `by` compared as a string.
