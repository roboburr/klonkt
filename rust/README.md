# Klonkt in Rust

De big-bang-herschrijving van de Node-server. Aanpak, stand en volgorde:
[docs/rust-rewrite.md](../docs/rust-rewrite.md).

Vanuit de wortel van de repo:

```bash
cargo test --manifest-path rust/Cargo.toml
```

```bash
cargo build --manifest-path rust/Cargo.toml && node rust/tools/parity.mjs
```
