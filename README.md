# beichen-cmdhide

Independent Rust/WASM command-visibility plugin for BeichenMC with Pl-Hide-Free-compatible config and per-group command hiding.

Target runtime: **BeichenMC `v0.2.0-mc26.3`** (`beichenmc:plugin` WIT / `wasm32-wasip2`).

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
