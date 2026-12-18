//! Integratietests voor Stap 6, ronde 2: `/account`, `/account/actor/*`,
//! `/account/delete*`, `/account/download/*` en PAP `/admin/*`.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{FORM, HASH, TestApp, TestResponse, cookie, enc, sid};

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-pap-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn path_str(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 1x1 transparante PNG (67 bytes), geldig voor `image` / sharp-alternatief.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

async fn login(t: &TestApp, user: &str) -> String {
    let r = t
        .send(
            "POST",
            "/auth/login",
            &[FORM, ("host", "klonkt.test")],
            &format!("username={}&password=geheim", enc(user)),
        )
        .await;
    assert_eq!(r.status, 302, "login {user}: {} {}", r.status, r.body);
    cookie(&r)
}

async fn send_multipart(
    t: &TestApp,
    uri: &str,
    cookie_hdr: &str,
    boundary: &str,
    body: Vec<u8>,
) -> TestResponse {
    let ct = format!("multipart/form-data; boundary={boundary}");
    let mut req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "klonkt.test")
        .header("origin", "http://klonkt.test")
        .header("cookie", cookie_hdr)
        .header("content-type", ct)
        .body(Body::from(body))
        .unwrap();
    let peer: std::net::SocketAddr = "203.0.113.9:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    t.request(req).await
}

fn multipart_file(boundary: &str, field: &str, filename: &str, mime: &str, data: &[u8], extra_fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in extra_fields {
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

fn parse_zip_entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos + 4 <= zip.len() && &zip[pos..pos + 4] == b"PK\x03\x04" {
        assert!(pos + 30 <= zip.len());
        let method = u16::from_le_bytes([zip[pos + 8], zip[pos + 9]]);
        assert_eq!(method, 0, "store-only ZIP verwacht");
        let comp_len = u32::from_le_bytes([zip[pos + 18], zip[pos + 19], zip[pos + 20], zip[pos + 21]]) as usize;
        let name_len = u16::from_le_bytes([zip[pos + 26], zip[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start + comp_len;
        assert!(data_end <= zip.len());
        let name = String::from_utf8(zip[name_start..name_start + name_len].to_vec()).unwrap();
        let data = zip[data_start..data_end].to_vec();
        out.push((name, data));
        pos = data_end;
    }
    assert!(&zip[pos..pos + 4] == b"PK\x01\x02" || &zip[pos..pos + 4] == b"PK\x05\x06");
    out
}

#[tokio::test]
async fn account_basis_profiel_taal_site_links_wachtwoord_oauth_en_avatar() {
    let tmp = TempDir::new();
    let media_dir = tmp.0.join("media");
    let avatar_dir = media_dir.join("avatars");
    let t = TestApp::new(&[
        ("MEDIA_PATH", media_dir.to_str().unwrap()),
        ("AVATAR_PATH", avatar_dir.to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);

    // Anonieme toegang -> redirect naar login.
    let r = t.get("/account").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/auth/login?next=%2Faccount")));

    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, lang) VALUES ('u1', 'alice', 'alice@t', ?, 'god', 'nl')",
        [HASH],
    );
    t.site("s1", "alice", true, "2026-01-01 00:00:00");
    t.exec("INSERT INTO oauth_clients (client_id, client_name, redirect_uris) VALUES ('app1', 'MijnApp', '[]')", []);
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, user_id, client_id, site_slug, scope) VALUES ('tokhash1', 'u1', 'app1', 'alice', 'read write')",
        [],
    );

    let c1 = login(&t, "alice").await;
    let c2 = login(&t, "alice").await;

    let r = t.get_with("/account", &[("cookie", &c1), ("host", "klonkt.test")]).await;
    assert_eq!(r.status, 200, "GET /account body={}", r.body);
    assert!(r.body.contains("alice@t") && r.body.contains("MijnApp"), "{}", r.body);

    // Profiel bijwerken (geldig + te korte gebruikersnaam geweigerd).
    let bad = t
        .send("POST", "/account/profile", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "username=x&email=alice%40t&bio=hoi")
        .await;
    assert_eq!(bad.status, 302);
    assert!(bad.header("location").unwrap().contains("error="));

    let ok = t
        .send("POST", "/account/profile", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "username=alice2&email=alice2%40t.test&bio=Korte%20bio")
        .await;
    assert_eq!(ok.status, 302);
    assert!(ok.header("location").unwrap().contains("success="), "{:?}", ok.headers);
    assert_eq!(t.one::<String>("SELECT username || '|' || email || '|' || coalesce(bio,'') FROM users WHERE id = 'u1'", []), "alice2|alice2@t.test|Korte bio");
    assert_eq!(t.session(&c1).unwrap()["user"]["username"], "alice2");

    // Taal opslaan.
    let lang = t
        .send("POST", "/account/lang", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "lang=de")
        .await;
    assert_eq!(lang.status, 302);
    assert_eq!(t.one::<String>("SELECT lang FROM users WHERE id = 'u1'", []), "de");
    assert_eq!(t.session(&c1).unwrap()["lang"], "de");

    // Site-titel en links bijwerken.
    let site_bad = t
        .send("POST", "/account/site", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "site_title=&site_tagline=test")
        .await;
    assert!(site_bad.header("location").unwrap().contains("error="));
    let site_ok = t
        .send("POST", "/account/site", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "site_title=Nieuwe%20Titel&site_tagline=Subtitel")
        .await;
    assert!(site_ok.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<String>("SELECT title || '|' || coalesce(tagline,'') FROM sites WHERE id = 's1'", []), "Nieuwe Titel|Subtitel");

    let links = t
        .send(
            "POST",
            "/account/links",
            &[FORM, ("cookie", &c1), ("host", "klonkt.test")],
            "profile_link_platform=website&profile_link_url=https%3A%2F%2Fexample.com",
        )
        .await;
    assert!(links.header("location").unwrap().contains("#links"));
    let links_json = t.one::<String>("SELECT profile_links FROM sites WHERE id = 's1'", []);
    assert!(links_json.contains("https://example.com"), "{links_json}");

    // OAuth-token intrekken.
    let rev = t
        .send("POST", "/account/oauth/revoke", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "token_hash=tokhash1")
        .await;
    assert!(rev.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM oauth_tokens", []), 0);

    // Avatar uploaden & verwijderen.
    let bad_av = send_multipart(&t, "/account/avatar", &c1, "B1", multipart_file("B1", "avatar", "doc.txt", "text/plain", b"nope", &[])).await;
    assert!(bad_av.header("location").unwrap().contains("error="));

    let ok_av = send_multipart(&t, "/account/avatar", &c1, "B2", multipart_file("B2", "avatar", "pic.png", "image/png", TINY_PNG, &[])).await;
    assert!(ok_av.header("location").unwrap().contains("success="), "{:?}", ok_av.headers);
    let av_url = t.one::<String>("SELECT coalesce(avatar_url,'') FROM users WHERE id = 'u1'", []);
    assert!(av_url.starts_with("/media/avatars/") && (av_url.ends_with(".webp") || av_url.ends_with(".png")), "{av_url}");
    let av_fname = av_url.strip_prefix("/media/avatars/").unwrap();
    assert!(avatar_dir.join(av_fname).is_file());

    let rem_av = t.send("POST", "/account/avatar/remove", &[FORM, ("cookie", &c1), ("host", "klonkt.test")], "").await;
    assert!(rem_av.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u1' AND avatar_url IS NOT NULL", []), 0);
    assert!(!avatar_dir.join(av_fname).exists());

    // Wachtwoord wijzigen -> andere sessies uitloggen.
    let pw_ok = t
        .send(
            "POST",
            "/account/password",
            &[FORM, ("cookie", &c1), ("host", "klonkt.test")],
            "current=geheim&new_password=nieuwegeheim&confirm=nieuwegeheim",
        )
        .await;
    assert!(pw_ok.header("location").unwrap().contains("success="));
    assert!(t.session(&c1).is_some(), "huidige sessie blijft");
    assert!(t.session(&c2).is_none(), "andere sessie uitgelogd");
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sessions WHERE sid = ?", [sid(&c2)]), 0);
}

#[tokio::test]
async fn pap_actor_settings_volglijst_en_follow_requests() {
    let tmp = TempDir::new();
    let t = TestApp::new(&[
        ("KLONKT_MODE", "pap"),
        ("MEDIA_PATH", tmp.path_str().as_str()),
        ("AVATAR_PATH", tmp.0.join("avatars").to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES ('u1', 'ann', 'ann@t', ?, 'god', 'pending')",
        [HASH],
    );
    t.exec(
        "INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'ann', 'Ann', 'u1', 1)",
        [],
    );
    let c = login(&t, "ann").await;

    // Pending mag geen actor-settings muteren.
    let r = t
        .send(
            "POST",
            "/account/actor/settings",
            &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "aliases=https%3A%2F%2Fold.example%2Fu&approve_followers=1",
        )
        .await;
    assert_eq!(r.status, 303);
    assert!(r.header("location").unwrap().contains("error="));

    // Nu goedgekeurd: settings opslaan en volglijst CSV opvragen + importeren.
    t.exec("UPDATE users SET pap_status = 'approved' WHERE id = 'u1'", []);
    let r = t
        .send(
            "POST",
            "/account/actor/settings",
            &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "aliases=https%3A%2F%2Fold.example%2Fu&approve_followers=1",
        )
        .await;
    assert_eq!(r.status, 303);
    assert!(r.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<i64>("SELECT approve_followers FROM sites WHERE id = 's1'", []), 1);
    assert_eq!(t.one::<String>("SELECT ap_aliases FROM sites WHERE id = 's1'", []), "[\"https://old.example/u\"]");

    // Lege volglijst -> error redirect; gevulde volglijst -> CSV.
    let empty_csv = t.get_with("/account/actor/following.csv", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(empty_csv.status, 303);
    assert!(empty_csv.header("location").unwrap().contains("error="));

    t.exec(
        "INSERT INTO ap_following (id, slug, actor_uri, handle, follow_id, status) VALUES (1, 'ann', 'https://remote.example/users/bob', '@bob@remote.example', 'act1', 'accepted')",
        [],
    );
    let csv = t.get_with("/account/actor/following.csv", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(csv.status, 200);
    assert_eq!(csv.header("content-type"), Some("text/csv; charset=utf-8"));
    assert!(csv.body.contains("bob@remote.example"), "{}", csv.body);

    // CSV import met dubbele/reeds gevolgd + ongeldig.
    let imp_bytes = multipart_file("CSVB", "csvfile", "following.csv", "text/csv", b"Account address\nbob@remote.example\nbad_entry\n", &[]);
    let imp = send_multipart(&t, "/account/actor/following", &c, "CSVB", imp_bytes).await;
    assert_eq!(imp.status, 303);
    assert!(imp.header("location").unwrap().contains("skipped"), "{:?}", imp.headers);

    // PAP avatar upload slaat pap_media_owners op; geschorst -> 403.
    let av = send_multipart(&t, "/account/avatar", &c, "B3", multipart_file("B3", "avatar", "a.png", "image/png", TINY_PNG, &[])).await;
    assert_eq!((av.status.as_u16(), av.header("location")), (302, Some("/account#actor")));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM pap_media_owners WHERE user_id = 'u1'", []), 1);

    // Openstaand volgverzoek intrekken (sent-follow-requests).
    t.exec(
        "INSERT INTO ap_following (id, slug, actor_uri, follow_id, status) VALUES (2, 'ann', 'https://other.example/u', 'https://klonkt.test/ap/users/ann#f2', 'pending')",
        [],
    );
    let retract = t
        .send(
            "POST",
            "/account/sent-follow-requests/retract",
            &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            &format!("actor_uri=https%3A%2F%2Fother.example%2Fu&id={}", enc("https://klonkt.test/ap/users/ann#f2")),
        )
        .await;
    assert_eq!((retract.status.as_u16(), retract.header("location")), (303, Some("/account#sent-follow-requests")));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM ap_following WHERE id = 2", []), 0);
}

#[tokio::test]
async fn pap_vertrek_closing_gate_download_zip_en_delete_now() {
    let tmp = TempDir::new();
    let media_dir = tmp.0.join("media");
    let t = TestApp::new(&[
        ("KLONKT_MODE", "pap"),
        ("MEDIA_PATH", media_dir.to_str().unwrap()),
        ("AVATAR_PATH", media_dir.join("avatars").to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES ('u1', 'ann', 'ann@t', ?, 'member', 'approved')",
        [HASH],
    );
    t.exec(
        "INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'ann', 'Ann', 'u1', 1)",
        [],
    );
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, type, created_at, updated_at) VALUES ('p1', 's1', 'u1', 'hallo', 'Hallo', '<p>Tekst</p>', 'published', 'post', '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z')",
        [],
    );
    let c = login(&t, "ann").await;

    // Onbekend download-type valt door naar 404.
    let bad_dl = t.get_with("/account/download/other", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(bad_dl.status, 404);

    // Zonder verklaringen -> 400.
    let miss = t
        .send("POST", "/account/delete", &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")], "password=geheim")
        .await;
    assert_eq!(miss.status, 400);

    // Verkeerd wachtwoord -> 403.
    let bad_pw = t
        .send(
            "POST",
            "/account/delete",
            &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "saved=1&moved=1&final=1&password=fout",
        )
        .await;
    assert_eq!(bad_pw.status, 403);

    // Geldig opzegverzoek -> closing-fase + closing_gate redirect.
    let ok = t
        .send(
            "POST",
            "/account/delete",
            &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "saved=1&moved=1&final=1&password=geheim",
        )
        .await;
    assert_eq!((ok.status.as_u16(), ok.header("location")), (303, Some("/account/delete")));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u1' AND pap_closing_at IS NOT NULL", []), 1);

    let gated = t.get_with("/account", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!((gated.status.as_u16(), gated.header("location")), (303, Some("/account/delete")));

    // Archief en persoonlijke data downloaden als valide store-only ZIP.
    let dl_posts = t.get_with("/account/download/posts", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(dl_posts.status, 200);
    assert_eq!(dl_posts.header("content-type"), Some("application/zip"));
    let entries = parse_zip_entries(&dl_posts.bytes);
    assert!(entries.iter().any(|(n, d)| n == "posts/p1.json" && String::from_utf8_lossy(d).contains("Hallo")));
    assert!(entries.iter().any(|(n, _)| n == "manifest.json"));

    let dl_data = t.get_with("/account/download/data", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(dl_data.status, 200);
    let data_entries = parse_zip_entries(&dl_data.bytes);
    assert!(data_entries.iter().any(|(n, d)| n == "account.json" && String::from_utf8_lossy(d).contains("\"username\": \"ann\"")));

    // Opheffing annuleren -> /account weer open.
    let cancel = t
        .send("POST", "/account/delete/cancel", &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")], "")
        .await;
    assert_eq!(cancel.status, 303);
    assert!(cancel.header("location").unwrap().starts_with("/account?success="));
    let un_gated = t.get_with("/account", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(un_gated.status, 200);

    // Opnieuw in closing zetten en meteen definitief wissen.
    t.send(
        "POST",
        "/account/delete",
        &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
        "saved=1&moved=1&final=1&password=geheim",
    )
    .await;
    let now_r = t
        .send("POST", "/account/delete/now", &[FORM, ("cookie", &c), ("origin", "http://klonkt.test"), ("host", "klonkt.test")], "final=1")
        .await;
    assert_eq!(now_r.status, 200);
    assert!(now_r.body.contains("@ann@klonkt.test"), "{}", now_r.body);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u1'", []), 0);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM pap_departed WHERE slug = 'ann'", []), 1);
    let tomb = t.get_with("/ap/users/ann", &[("host", "klonkt.test")]).await;
    assert_eq!(tomb.status, 200);
    assert_eq!(tomb.json()["type"], "Person");
    let gone = t.get_with("/ap/users/ann/followers", &[("host", "klonkt.test")]).await;
    assert_eq!(gone.status, 410);
    let wf_gone = t.get_with("/.well-known/webfinger?resource=acct%3Aann%40klonkt.test", &[("host", "klonkt.test")]).await;
    assert_eq!(wf_gone.status, 410);
}

#[tokio::test]
async fn pap_admin_beheer_moderatie_community_storage_en_audit() {
    let tmp = TempDir::new();
    let media_dir = tmp.0.join("media");
    let t = TestApp::new(&[
        ("KLONKT_MODE", "pap"),
        ("MEDIA_PATH", media_dir.to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    // u_admin (god), u_mod (pap_moderator = 1), u_member (pending).
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES ('u1', 'baas', 'baas@t', ?, 'god', 'approved')",
        [HASH],
    );
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status, pap_moderator) VALUES ('u2', 'modo', 'mod@t', ?, 'member', 'approved', 1)",
        [HASH],
    );
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES ('u3', 'lid', 'lid@t', ?, 'member', 'pending')",
        [HASH],
    );
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'Baas', 'u1', 1)", []);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s3', 'lid', 'Lid', 'u3', 0)", []);
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, type, created_at, updated_at) VALUES ('p1', 's3', 'u3', 'b1', 'Bericht', '<p>Meld</p>', 'published', 'post', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    );
    let post_uri = "http://klonkt.test/ap/notes/p1";
    t.exec(
        "INSERT INTO ap_reports (id, slug, actor_uri, content, objects, seen) VALUES (1, 'lid', 'https://other.example/u', 'spam', ?, 0)",
        [serde_json::json!([post_uri]).to_string()],
    );

    let c_admin = login(&t, "baas").await;
    let c_mod = login(&t, "modo").await;
    let c_lid = login(&t, "lid").await;

    // Gewone gebruiker -> 403.
    assert_eq!(t.get_with("/admin", &[("cookie", &c_lid), ("host", "klonkt.test")]).await.status, 403);
    // Moderator -> /admin redirect naar /admin/reports; geen toegang tot /admin/activity.
    let mod_root = t.get_with("/admin", &[("cookie", &c_mod), ("host", "klonkt.test")]).await;
    assert_eq!((mod_root.status.as_u16(), mod_root.header("location")), (302, Some("/admin/reports")));
    assert_eq!(t.get_with("/admin/activity", &[("cookie", &c_mod), ("host", "klonkt.test")]).await.status, 403);

    // Admin -> /admin redirect naar /admin/activity.
    let adm_root = t.get_with("/admin", &[("cookie", &c_admin), ("host", "klonkt.test")]).await;
    assert_eq!((adm_root.status.as_u16(), adm_root.header("location")), (302, Some("/admin/activity")));

    // Account goedkeuren + nieuw pending account aanmaken.
    let rev = t
        .send(
            "POST",
            "/admin/accounts/u3/review",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "status=approved",
        )
        .await;
    assert_eq!(rev.status, 303, "review body={}", rev.body);
    assert_eq!(t.one::<String>("SELECT pap_status FROM users WHERE id = 'u3'", []), "approved");

    let crt_bad = t
        .send(
            "POST",
            "/admin/accounts",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "username=nieuwlid&password=geheim123",
        )
        .await;
    assert_eq!(crt_bad.status, 400, "crt_bad body={}", crt_bad.body);

    let crt = t
        .send(
            "POST",
            "/admin/accounts",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "username=nieuwlid&email=nieuwlid%40t.test&password=geheim123",
        )
        .await;
    assert_eq!(crt.status, 303);
    assert_eq!(t.one::<String>("SELECT pap_status FROM users WHERE username = 'nieuwlid'", []), "pending");

    // Schorsen & herstellen.
    let susp = t
        .send(
            "POST",
            "/admin/users/u3/suspension",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "action=suspend",
        )
        .await;
    assert_eq!(susp.status, 303);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u3' AND pap_suspended_at IS NOT NULL", []), 1);
    let rest = t
        .send(
            "POST",
            "/admin/users/u3/suspension",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "action=restore",
        )
        .await;
    assert_eq!(rest.status, 303);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u3' AND pap_suspended_at IS NULL", []), 1);

    // Moderator rapport bekijken, bericht verbergen & melding afhandelen.
    let rep_page = t.get_with("/admin/reports?status=pending", &[("cookie", &c_mod), ("host", "klonkt.test")]).await;
    assert_eq!(rep_page.status, 200);
    assert!(rep_page.body.contains("Bericht"), "{}", rep_page.body);

    let hide = t
        .send(
            "POST",
            "/admin/reports/1/posts/p1",
            &[FORM, ("cookie", &c_mod), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "action=hide",
        )
        .await;
    assert_eq!(hide.status, 303);
    assert_eq!(t.one::<String>("SELECT status FROM posts WHERE id = 'p1'", []), "moderated");

    let mark_seen = t
        .send(
            "POST",
            "/admin/reports/1/review",
            &[FORM, ("cookie", &c_mod), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "seen=1",
        )
        .await;
    assert_eq!(mark_seen.status, 303);
    assert_eq!(t.one::<i64>("SELECT seen FROM ap_reports WHERE id = 1", []), 1);

    // Community-afbeelding + regels opslaan via multipart.
    let comm_body = multipart_file(
        "CB1",
        "graphic",
        "hero.png",
        "image/png",
        TINY_PNG,
        &[("graphicAlt", "Logo"), ("description", "Over ons"), ("rules", "Wees aardig\nGeen spam")],
    );
    let comm_post = send_multipart(&t, "/admin/community", &c_admin, "CB1", comm_body).await;
    assert_eq!((comm_post.status.as_u16(), comm_post.header("location")), (303, Some("/admin/community?saved=1")));
    let comm_get = t.get_with("/admin/community?saved=1", &[("cookie", &c_admin), ("host", "klonkt.test")]).await;
    assert_eq!(comm_get.status, 200);
    assert!(comm_get.body.contains("Wees aardig"));

    // Overige beheertabs: audit, storage + clear, stats, updates, manual.
    for path in ["/admin/audit", "/admin/storage", "/admin/stats", "/admin/updates", "/admin/manual"] {
        let r = t.get_with(path, &[("cookie", &c_admin), ("host", "klonkt.test")]).await;
        assert_eq!(r.status, 200, "{path}");
    }
    let clr = t
        .send(
            "POST",
            "/admin/storage/thumbnails/clear",
            &[FORM, ("cookie", &c_admin), ("origin", "http://klonkt.test"), ("host", "klonkt.test")],
            "",
        )
        .await;
    assert_eq!((clr.status.as_u16(), clr.header("location")), (303, Some("/admin/storage?cleared=1")));
}
