//! AudioEmbedService, paidTeaser en renderPostBodyHtml naast Node. Elk record
//! in tests/fixtures/embed-cases.json is wat Node van een invoer maakte (zie
//! rust/tools/dump-embed-cases.mjs); hier moet Rust er byte voor byte
//! hetzelfde van maken.

mod common;

use std::borrow::Cow;
use std::sync::LazyLock;

use klonkt::ap::music::sql_json;
use klonkt::{embed, post_body};
use regex::Regex;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

const CASES: &str = include_str!("fixtures/embed-cases.json");

fn fixture() -> Value {
    serde_json::from_str(CASES).expect("embed-cases.json is JSON")
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("geen tekst: {v}"))
}

fn opt(v: &Value) -> Option<&str> {
    v.as_str()
}

/// Rust toont op een cassettelabel alleen tekst. De Node-fixtures houden
/// hun originele HTML; alleen de hoesregel op het label valt weg.
fn verwacht_html(node_html: &str) -> Cow<'_, str> {
    static CASSETTE_HOES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(<div class="tape-label-main">\n)        (?:<img class="tape-label-thumb" src="[^"]*" alt="" loading="lazy">)?\n"#).unwrap()
    });
    CASSETTE_HOES.replace_all(node_html, "${1}")
}

/// Een opzoeker zoals het script hem bouwde: sleutel naar waarde.
fn lookup(map: &Value) -> impl FnMut(&str) -> Option<Value> + '_ {
    move |k| map.get(k).cloned()
}

/// Een vaste reeks albumblok-id's, zoals Node ze uit Math.random kreeg.
fn dom_ids(c: &Value) -> impl FnMut() -> String + '_ {
    let mut ids = c["domIds"].as_array().expect("domIds").iter();
    move || s(ids.next().expect("Rust vraagt meer albumblok-id's dan Node")).to_owned()
}

/// Wat Rust van één record maakt, als JSON-waarde zoals Node hem schreef.
fn run(c: &Value) -> Value {
    let a = &c["args"];
    let str_or_null = |o: Option<String>| o.map_or(Value::Null, Value::from);
    match s(&c["fn"]) {
        "detectProvider" => embed::detect_provider(s(&a[0])).map_or(Value::Null, |d| d.to_value()),
        "generateIframe" => str_or_null(embed::generate_iframe(&embed::detect_provider(s(&a[0])).unwrap())),
        "detectMediaFile" => {
            embed::detect_media_file(s(&a[0])).map_or(Value::Null, |m| json!({ "kind": m.kind, "url": m.url }))
        }
        "mediaFileEmbed" => str_or_null(embed::media_file_embed(s(&a[0]))),
        "spotifyIframe" => json!(embed::spotify_iframe(s(&a[0]["type"]), s(&a[0]["id"]))),
        "bandcampIframe" => json!(embed::bandcamp_iframe(s(&a[0]["url"]))),
        "soundcloudIframe" => json!(embed::soundcloud_iframe(s(&a[0]["url"]))),
        "applemusicIframe" => str_or_null(embed::applemusic_iframe(s(&a[0]["url"]))),
        "youtubeIframe" => json!(embed::youtube_iframe(opt(&a[0]["id"]), opt(&a[0]["ref"]))),
        "vimeoIframe" => json!(embed::vimeo_iframe(s(&a[0]["id"]))),
        "embedPlaceholder" => json!(embed::embed_placeholder(s(&a[0]), s(&a[1]), opt(&a[2]), s(&a[3]))),
        "autoembed" => json!(embed::autoembed(s(&a[0]))),
        "embedMediaShortcodes" => json!(embed::embed_media_shortcodes(s(&a[0]))),
        "embedExternalLinkShortcodes" => json!(embed::embed_external_link_shortcodes(s(&a[0]))),
        "embedTrackShortcodes" => json!(embed::embed_track_shortcodes(s(&a[0]), lookup(&a[1]))),
        "embedAlbumShortcodes" => json!(embed::embed_album_shortcodes_with(s(&a[0]), lookup(&a[1]), dom_ids(c))),
        "embedPlaylistShortcodes" => {
            json!(embed::embed_playlist_shortcodes(s(&a[0]), lookup(&a[1]), a[2]["isAdmin"].as_bool().unwrap()))
        }
        "renderTape" => {
            let t = &a[0];
            json!(embed::render_tape(&embed::Tape {
                dom_id: s(&t["domId"]),
                id: s(&t["id"]),
                title_h: s(&t["titleH"]),
                artist_h: s(&t["artistH"]),
                meta_line: s(&t["metaLine"]),
                first_url: s(&t["firstUrl"]),
                album_json: s(&t["albumJson"]),
                tracks: t["tracks"].as_array().unwrap(),
                is_admin: t["isAdmin"].as_bool().unwrap(),
            }))
        }
        "platformLabel" => json!(embed::platform_label(s(&a[0]))),
        "detectLinkPlatform" => embed::detect_link_platform(s(&a[0])).map_or(Value::Null, Value::from),
        "escape" => json!(embed::escape(s(&a[0]))),
        "openInLinks" => json!(embed::open_in_links(&a[0])),
        "paidTeaser" => {
            let max = a.get(1).and_then(Value::as_u64).unwrap_or(280) as usize;
            json!(post_body::paid_teaser(&a[0], max))
        }
        other => panic!("onbekende functie {other}"),
    }
}

/// Waar twee teksten voor het eerst uiteenlopen, met wat eromheen staat.
fn diff(got: &str, want: &str) -> String {
    let at = got.bytes().zip(want.bytes()).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
    let around = |t: &str| {
        let mut from = at.saturating_sub(60).min(t.len());
        while !t.is_char_boundary(from) {
            from -= 1;
        }
        let mut to = (at + 60).min(t.len());
        while !t.is_char_boundary(to) {
            to += 1;
        }
        t[from..to].to_owned()
    };
    format!("byte {at}\n  rust: {:?}\n  node: {:?}", around(got), around(want))
}

#[test]
fn elke_functie_zoals_in_node() {
    let f = fixture();
    let mut wrong = Vec::new();
    let mut n = 0;
    for c in f["cases"].as_array().unwrap() {
        if c["fn"] == "renderPostBodyHtml" {
            continue;
        }
        n += 1;
        let got = run(c);
        let want = match c["out"].as_str() {
            Some(html) => json!(verwacht_html(html)),
            None => c["out"].clone(),
        };
        // Als tekst vergeleken, zodat ook de volgorde van de velden telt.
        let (g, w) = (serde_json::to_string(&got).unwrap(), serde_json::to_string(&want).unwrap());
        if g != w {
            let detail = match (got.as_str(), want.as_str()) {
                (Some(g), Some(w)) => diff(g, w),
                _ => format!("\n  rust: {g}\n  node: {w}"),
            };
            wrong.push(format!("{}({}): {detail}", c["fn"], c["args"]));
        }
    }
    assert!(n > 300, "te weinig gevallen: {n}");
    assert!(wrong.is_empty(), "{} van {n} anders dan Node:\n\n{}", wrong.len(), wrong.join("\n\n"));
}

/// Een rij als JSON-object, zoals better-sqlite3 hem gaf.
fn row(conn: &rusqlite::Connection, sql: &str, id: &str) -> Value {
    let mut stmt = conn.prepare(sql).unwrap();
    let names: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
    stmt.query_row([id], |r| {
        let mut m = Map::new();
        for (i, name) in names.iter().enumerate() {
            m.insert(name.clone(), sql_json(&r.get::<_, Sql>(i)?));
        }
        Ok(Value::Object(m))
    })
    .unwrap()
}

fn param(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::String(t) => Sql::Text(t.clone()),
        Value::Number(n) => n.as_i64().map_or_else(|| Sql::Real(n.as_f64().unwrap()), Sql::Integer),
        other => panic!("geen SQL-waarde: {other}"),
    }
}

#[test]
fn het_lijf_van_een_post_zoals_in_node() {
    let f = fixture();
    let (db, _file) = common::fresh_db();
    let conn = db.conn().unwrap();
    for stmt in f["seed"].as_array().unwrap() {
        let params: Vec<Sql> = stmt[1].as_array().unwrap().iter().map(param).collect();
        conn.execute(s(&stmt[0]), rusqlite::params_from_iter(params)).unwrap_or_else(|e| panic!("{}: {e}", stmt[0]));
    }
    let mut n = 0;
    for c in f["cases"].as_array().unwrap().iter().filter(|c| c["fn"] == "renderPostBodyHtml") {
        n += 1;
        let a = &c["args"];
        let site = row(&conn, "SELECT * FROM sites WHERE id = ?", s(&a["site"]));
        let post = row(&conn, "SELECT * FROM posts WHERE id = ?", s(&a["post"]));
        let got = post_body::render_post_body_html_with(
            &conn,
            a["audio"].as_bool().unwrap(),
            &site,
            &post,
            a["isAdmin"].as_bool().unwrap(),
            dom_ids(c),
        )
        .unwrap();
        let want = verwacht_html(s(&c["out"]));
        assert!(got == want, "renderPostBodyHtml({a}): {}", diff(&got, &want));
    }
    assert!(n >= 10, "te weinig gevallen: {n}");
}

#[test]
fn de_publieke_variant_maakt_zelf_een_album_id() {
    let (db, _file) = common::fresh_db();
    let conn = db.conn().unwrap();
    let site = json!({ "id": "s1", "enable_audio_player": 1 });
    let post = json!({ "content": "[[album:Niets]] #tag" });
    let html = post_body::render_post_body_html(&conn, true, &site, &post, false).unwrap();
    assert_eq!(html, "[[album:Niets]] <a href=\"/tag/tag\" class=\"mention hashtag\" rel=\"tag\">#tag</a>");
}
