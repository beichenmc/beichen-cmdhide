# Changelog

## 0.1.3 - 2026-12-10
- Cache resolved viewer policy for command preprocess checks, hoist `commands::root_names()` in `regroup_all`, and shrink release WASM binary and stack size.

## 0.1.2 - 2026-12-10
- Support child-group inheritance overrides in `policy::Config::policy_for`: allow-list `!cmd` entries remove inherited commands, and block-list positive `cmd` entries re-allow inherited `!cmd` blocks.
- Enforce `op-protection` during the periodic online viewer sweep in `regroup_all` so unauthorized operators granted op mid-session are caught as well.
- Add unit tests for block-list unblocking, allow-list exclusion, and cyclic group inheritance.
