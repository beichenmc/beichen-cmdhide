# Changelog

## Unreleased
- Add the `beichen.cmdhide.bypass` permission (configurable via `bypass-permission`, manifest default `op`): holders see every command root regardless of group, re-applied within the 5 s policy sweep; an explicit deny wins over OP and defaults.
- Merge file `groups` over the built-in defaults by name instead of replacing them, so partial deployment configs retain the `default` fallback and `bypass` groups; write the generic starter `config.yml` on first enable when the file is absent.
- Suppress the fake plugin-list/version reply for viewers explicitly denied `bukkit.command.plugins`/`bukkit.command.version`.

## 0.1.3 - 2026-12-10
- Cache resolved viewer policy for command preprocess checks, hoist `commands::root_names()` in `regroup_all`, and shrink release WASM binary and stack size.

## 0.1.2 - 2026-12-10
- Support child-group inheritance overrides in `policy::Config::policy_for`: allow-list `!cmd` entries remove inherited commands, and block-list positive `cmd` entries re-allow inherited `!cmd` blocks.
- Enforce `op-protection` during the periodic online viewer sweep in `regroup_all` so unauthorized operators granted op mid-session are caught as well.
- Add unit tests for block-list unblocking, allow-list exclusion, and cyclic group inheritance.
