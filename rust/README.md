# Klonkt in Rust

> **Onaf: niet uitrollen.** Node (`npm start`) blijft de server. De
> Rust-server kan de openbare kant van een site, ActivityPub-lezen en
> inloggen, maar nog geen federatie schrijven (inbox, bezorging), geen
> beheer, geen achtergrondwerk en geen og-kaart. Wat klaar is en wat nog
> ontbreekt: [docs/rust-rewrite.md](../docs/rust-rewrite.md), onder "Stand".
> Uitrollen alleen met uitdrukkelijke toestemming van Robin. Wie het werk
> overneemt, begint bij [de overdracht](../docs/rust-rewrite-handover.md).

De big-bang-herschrijving van de Node-server. Aanpak, stand en volgorde:
[docs/rust-rewrite.md](../docs/rust-rewrite.md).

Vanuit de wortel van de repo:

```bash
cargo test --manifest-path rust/Cargo.toml
```

```bash
cargo build --manifest-path rust/Cargo.toml && node rust/tools/parity.mjs
```
