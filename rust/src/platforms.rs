//! De platformen van de profiellinks (PlatformIcons.js): naam, merkkleur en
//! pictogram per sleutel. `data/platforms.json` komt uit
//! `tools/dump-platforms.mjs`.

use std::sync::LazyLock;

use serde_json::Value;

static CATALOG: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/platforms.json")).expect("data/platforms.json is geldige JSON"));

/// `PLATFORMS`: een object met een veld per platform, in de volgorde van Node.
pub fn catalog() -> &'static Value {
    &CATALOG
}
