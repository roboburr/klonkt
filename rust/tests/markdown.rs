//! `markdown::render` tegen wat marked ervan maakte
//! (tests/fixtures/markdown-cases.json, uit tools/dump-markdown-cases.mjs):
//! de drie changelogs en een rij losse gevallen.

use serde_json::Value;

/// Gevallen waar Rust bewust of noodgedwongen anders is dan marked, met de
/// reden. Zie docs/rust-rewrite.md.
const ANDERS: &[(&str, &str)] = &[];

#[test]
fn zoals_marked() {
    let data: Value = serde_json::from_str(include_str!("fixtures/markdown-cases.json")).unwrap();
    let mut fout = Vec::new();
    for g in data.as_array().unwrap() {
        let naam = g["naam"].as_str().unwrap();
        if ANDERS.iter().any(|(n, _)| *n == naam) {
            continue;
        }
        let ik = klonkt::markdown::render(g["md"].as_str().unwrap());
        let zij = g["html"].as_str().unwrap();
        if ik != zij {
            let i = ik.bytes().zip(zij.bytes()).take_while(|(a, b)| a == b).count();
            let van = i.saturating_sub(60);
            let stuk = |s: &str| s.get(van..(i + 80).min(s.len())).unwrap_or("").to_owned();
            fout.push(format!("{naam}\n  rust:   {:?}\n  marked: {:?}", stuk(&ik), stuk(zij)));
        }
    }
    assert!(fout.is_empty(), "{} van {} anders:\n{}", fout.len(), data.as_array().unwrap().len(), fout.join("\n"));
}
