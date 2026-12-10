//! De diensten van de postpagina naast Node: elk geval uit
//! tests/fixtures/post-services-cases.json, gemaakt door
//! rust/tools/dump-post-services.mjs met de echte Node-functies, gaat hier door
//! de Rust-functie, op een database met dezelfde rijen.
//!
//! Gelijk is gelijk als JSON.stringify (de bytes) én als serde-waarde: een
//! getal dat JavaScript als geheel getal schrijft, moet hier ook een geheel
//! getal zijn, anders schrijft een template `2.0` waar Node `2` schreef. Waar
//! Node gooide, hoort Rust een fout te geven.

mod common;

use klonkt::{interactions, js, music_meta, paid, poll_view};
use serde_json::{Value, json};

const CASES: &str = include_str!("fixtures/post-services-cases.json");

/// De uitkomst van één geval: een waarde, of een fout waar Node gooide.
fn run(conn: &rusqlite::Connection, f: &str, a: &[Value], secret_key: &paid::PaidKey) -> Result<Value, String> {
    let s = |i: usize| a[i].as_str().expect("tekst");
    let err = |e: rusqlite::Error| e.to_string();
    match f {
        "getInteractions" => interactions::get_interactions(conn, &a[0], s(1), &a[2]).map_err(err),
        "ownPollView" => poll_view::own_poll_view(conn, &a[0]).map_err(err),
        "MusicMeta.build" => music_meta::build(conn, s(0), &a[1], &a[2]).map_err(err),
        "postAudioFediOpen" => Ok(json!(paid::post_audio_fedi_open(conn, &a[0], s(1)))),
        "requiredCents" => paid::required_cents(conn, &a[0], &a[1]).map_err(err),
        "patreonUrl" => paid::patreon_url(conn, &a[0]).map_err(err),
        "verifyBlob" => Ok(paid::verify_blob(s(0)).unwrap_or(Value::Null)),
        "signBlob" => {
            let payload = a[0].as_object().expect("een object");
            Ok(json!(paid::sign_blob_with(secret_key, payload, a[1].as_f64().expect("exp"), s(2))))
        }
        "verifyBlobWith" => {
            let now = jiff::Timestamp::now().as_millisecond() as f64;
            Ok(paid::verify_blob_with(&paid::PaidKey::from_secret(s(0)), s(1), now).unwrap_or(Value::Null))
        }
        other => panic!("onbekende functie {other}"),
    }
}

#[test]
fn de_diensten_van_de_postpagina_antwoorden_als_node() {
    let data: Value = serde_json::from_str(CASES).expect("de gevallen zijn JSON");
    let file = common::fresh_file();
    let conn = rusqlite::Connection::open(&file.0).expect("database openen");
    // De rijen verwijzen naar gebruikers en media die er niet zijn.
    conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
    conn.execute_batch("BEGIN").unwrap();
    for sql in data["seed"].as_array().expect("seed") {
        conn.execute_batch(sql.as_str().unwrap()).unwrap_or_else(|e| panic!("{e}: {sql}"));
    }
    conn.execute_batch("COMMIT").unwrap();
    let key = paid::PaidKey::from_secret(data["secret"].as_str().expect("secret"));
    paid::install_key(key.clone());

    let cases = data["cases"].as_array().expect("cases");
    let mut fouten = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().unwrap();
        let args = c["args"].as_array().unwrap();
        let got = run(&conn, f, args, &key);
        let label = format!("#{i} {f}({})", js::stringify(&Value::Array(args.clone())).chars().take(120).collect::<String>());
        match (c.get("error"), got) {
            (Some(e), Ok(v)) => fouten.push(format!("{label}\n  Node gooide {e}\n  Rust gaf    {}", js::stringify(&v))),
            (Some(_), Err(_)) => {}
            (None, Err(e)) => fouten.push(format!("{label}\n  Rust gooide {e}")),
            (None, Ok(v)) => {
                let want = &c["out"];
                if js::stringify(&v) != js::stringify(want) {
                    fouten.push(format!("{label}\n  Node {}\n  Rust {}", js::stringify(want), js::stringify(&v)));
                } else if &v != want {
                    fouten.push(format!("{label}\n  dezelfde JSON, andere getalsoorten:\n  Node {want:?}\n  Rust {v:?}"));
                }
            }
        }
    }
    assert!(fouten.is_empty(), "{} van {} gevallen anders dan Node:\n\n{}", fouten.len(), cases.len(), fouten.join("\n\n"));
    assert!(cases.len() > 100, "de gevallen zijn er allemaal");
}
