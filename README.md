# beichen-cmdhide

Independent Rust/WASM command-visibility plugin for BeichenMC with Pl-Hide-Free-compatible config and per-group command hiding.

Target runtime: **BeichenMC `v0.4.1-mc26.4`** (`beichenmc:plugin` WIT / `wasm32-wasip2`).

## Configuration & permissions

`plugins/cmdhide/config.yml` is written on first enable from the generic built-in defaults. File `groups` merge over those defaults by name, so a deployment only defines its own tiers (for example a `default` group whose block list hides staff-only roots, tiers above it re-allowing specific roots by listing them positively, and a `bypass` group). Viewers holding the bypass permission (`bypass-permission`, default `beichen.cmdhide.bypass`, manifest default `op`) see every root regardless of group; an explicit deny of that node in the permission backend wins over OP and defaults. Group changes and bypass grant/revoke are re-applied within the 5 s policy sweep.

## Build

```bash
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

Output component: `target/wasm32-wasip2/release/cmdhide.wasm`

### Host unit tests

```bash
cargo test --target x86_64-unknown-linux-gnu
```

## Interoperability Notice

This is an independent Rust implementation built for BeichenMC. No upstream source code is copied or bundled. Not affiliated with or endorsed by Pl-Hide-Free or its authors.

## License

MIT License (see `LICENSE`).
