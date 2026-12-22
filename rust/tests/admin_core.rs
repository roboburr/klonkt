//! Integratietests voor Stap 6, ronde 3:
//! `/admin`, `/admin/handleiding`, `/admin/users/*`, `/admin/sites/*`,
//! `/admin/settings/*`, `/admin/seo/*`, `/admin/stats/*`, `/admin/updates/*`,
//! `/admin/patreon/*`, `/admin/paid/*`, `/admin/epk`, `/admin/newsletter/*`,
//! `/admin/shows/*`, `/admin/push` en `/push/*`.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{FORM, HASH, TestApp, TestResponse, cookie, enc};

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-r3-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
    assert_eq!(r.status, 302, "login {user}: {}", r.body);
    cookie(&r)
}

async fn send_multipart(t: &TestApp, uri: &str, cookie_hdr: &str, boundary: &str, body: Vec<u8>) -> TestResponse {
    let mut req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "klonkt.test")
        .header("origin", "http://klonkt.test")
        .header("cookie", cookie_hdr)
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(Body::from(body))
        .unwrap();
    let peer: std::net::SocketAddr = "203.0.113.9:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    t.request(req).await
}

fn multipart_file(boundary: &str, field: &str, filename: &str, mime: &str, data: &[u8], extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in extra {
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

#[tokio::test]
async fn admin_en_my_site_en_handleiding() {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test")]);
    let anon = t.get_with("/admin", &[("host", "klonkt.test")]).await;
    assert_eq!((anon.status.as_u16(), anon.header("location")), (302, Some("/auth/login?next=%2Fadmin")));

    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'baas', 'baas@t.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'zonder', 'zonder@t.test', ?, 'member')", [HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u3', 'met', 'met@t.test', ?, 'member')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'HoofdSite', 'u1', 1)", []);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s3', 'met', 'EigenHub', 'u3', 0)", []);
    t.exec("INSERT INTO posts (id, site_id, author_id, slug, title, content, status) VALUES ('p1', 's1', 'u1', 'c1', 'ConceptEen', '<p>x</p>', 'draft')", []);
    t.exec("INSERT INTO posts (id, site_id, author_id, slug, title, content, status) VALUES ('p3', 's3', 'u3', 'e1', 'MijnPost', '<p>x</p>', 'draft')", []);

    let c_zonder = login(&t, "zonder").await;
    assert_eq!(t.get_with("/admin", &[("cookie", &c_zonder), ("host", "klonkt.test")]).await.status, 403);

    let c_met = login(&t, "met").await;
    let hub = t.get_with("/admin", &[("cookie", &c_met), ("host", "klonkt.test")]).await;
    assert_eq!(hub.status, 200, "my-site body={}", hub.body);
    assert!(hub.body.contains("EigenHub") && hub.body.contains("MijnPost"));

    let c_baas = login(&t, "baas").await;
    let adm = t.get_with("/admin", &[("cookie", &c_baas), ("host", "klonkt.test")]).await;
    assert_eq!(adm.status, 200, "admin body={}", adm.body);
    assert!(adm.body.contains("HoofdSite") && adm.body.contains("ConceptEen"));

    let help = t.get_with("/admin/handleiding", &[("cookie", &c_baas), ("host", "klonkt.test")]).await;
    assert_eq!(help.status, 200);
}

#[tokio::test]
async fn admin_users_en_sites_beheer() {
    let tmp = TempDir::new();
    let media_dir = tmp.0.join("media");
    let avatar_dir = media_dir.join("avatars");
    let t = TestApp::new(&[
        ("MEDIA_PATH", media_dir.to_str().unwrap()),
        ("AVATAR_PATH", avatar_dir.to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'baas', 'baas@t.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'lid', 'lid@t.test', ?, 'member')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'BaasSite', 'u1', 1)", []);

    let c_lid = login(&t, "lid").await;
    let c_god = login(&t, "baas").await;
    assert_eq!(t.get_with("/admin/users", &[("cookie", &c_lid), ("host", "klonkt.test")]).await.status, 403);
    assert_eq!(t.get_with("/admin/sites", &[("cookie", &c_lid), ("host", "klonkt.test")]).await.status, 403);

    // Gebruikerslijst & rolwijzigingen.
    let ul = t.get_with("/admin/users", &[("cookie", &c_god), ("host", "klonkt.test")]).await;
    assert_eq!(ul.status, 200, "users body={}", ul.body);
    assert!(ul.body.contains("lid"));

    let self_demote = t.send("POST", "/admin/users/u1/role", &[FORM, ("cookie", &c_god), ("host", "klonkt.test")], "role=member").await;
    assert!(self_demote.header("location").unwrap().contains("error="));
    assert_eq!(t.one::<String>("SELECT role FROM users WHERE id = 'u1'", []), "god");

    let promote = t.send("POST", "/admin/users/u2/role", &[FORM, ("cookie", &c_god), ("host", "klonkt.test")], "role=admin").await;
    assert!(promote.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<String>("SELECT role FROM users WHERE id = 'u2'", []), "admin");

    // Sites aanmaken, foto uploaden, bewerken, primair maken & verwijderen.
    let new_p = t.get_with("/admin/sites/new", &[("cookie", &c_god), ("host", "klonkt.test")]).await;
    assert_eq!(new_p.status, 200, "new site body={}", new_p.body);

    let reserved = t.send("POST", "/admin/sites/create", &[FORM, ("cookie", &c_god), ("host", "klonkt.test")], "slug=admin&title=X").await;
    assert!(reserved.header("location").unwrap().contains("error="));

    let create_ok = t
        .send(
            "POST",
            "/admin/sites/create",
            &[FORM, ("cookie", &c_god), ("host", "klonkt.test")],
            "slug=tweede&title=Tweede%20Site&owner_id=u2",
        )
        .await;
    assert_eq!((create_ok.status.as_u16(), create_ok.header("location")), (302, Some("/admin/sites/tweede/edit?success=Site%20aangemaakt")));
    assert_eq!(t.one::<String>("SELECT role FROM site_members WHERE user_id = 'u2'", []), "admin");

    let up = send_multipart(&t, "/admin/sites/upload-photo", &c_god, "SP1", multipart_file("SP1", "photo", "a.png", "image/png", TINY_PNG, &[])).await;
    assert_eq!(up.status, 200);
    assert_eq!(up.json()["ok"], true);

    let edit_p = t.get_with("/admin/sites/tweede/edit", &[("cookie", &c_god), ("host", "klonkt.test")]).await;
    assert_eq!(edit_p.status, 200, "edit site body={}", edit_p.body);

    let save = t
        .send(
            "POST",
            "/admin/sites/tweede/save",
            &[FORM, ("cookie", &c_god), ("host", "klonkt.test")],
            "title=Bijgewerkt&palette=forest&accent=%2316a34a&feed_alt_view=timeline&is_public=1",
        )
        .await;
    assert!(save.header("location").unwrap().contains("success=Opgeslagen"));
    assert_eq!(t.one::<String>("SELECT title || '|' || palette || '|' || accent || '|' || feed_view_default FROM sites WHERE slug = 'tweede'", []), "Bijgewerkt|forest|#16a34a|timeline");

    let prim = t.send("POST", "/admin/sites/tweede/make-primary", &[FORM, ("cookie", &c_god), ("host", "klonkt.test")], "").await;
    assert!(prim.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<i64>("SELECT is_primary FROM sites WHERE slug = 'tweede'", []), 1);
    assert_eq!(t.one::<i64>("SELECT is_primary FROM sites WHERE slug = 'baas'", []), 0);

    // Gebruiker verwijderen wist diens sites atomisch mee.
    let del_u = t.send("POST", "/admin/users/u2/delete", &[FORM, ("cookie", &c_god), ("host", "klonkt.test")], "").await;
    assert!(del_u.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users WHERE id = 'u2'", []), 0);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sites WHERE slug = 'tweede'", []), 0);
}

#[tokio::test]
async fn admin_settings_seo_stats_updates_en_paid() {
    let tmp = TempDir::new();
    let media_dir = tmp.0.join("media");
    let hero_dir = media_dir.join("hero");
    let t = TestApp::new(&[
        ("MEDIA_PATH", media_dir.to_str().unwrap()),
        ("HERO_PATH", hero_dir.to_str().unwrap()),
        ("PAID_SECRET", "een-heel-lang-geheim-voor-cryptobox"),
        ("KLONKT_PREMIUM_ENABLED", "off"),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'baas', 'baas@t.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'BaasSite', 'u1', 1)", []);
    let c = login(&t, "baas").await;

    // Instellingen inclusief hero-afbeelding upload + SMTP + footer + AP-modus.
    assert_eq!(t.get_with("/admin/settings", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let mp = multipart_file("H1", "hub_hero_file", "hero.png", "image/png", TINY_PNG, &[("hub_tagline", "Tag!"), ("timezone", "Europe/Amsterdam"), ("default_lang", "nl")]);
    let save_set = send_multipart(&t, "/admin/settings", &c, "H1", mp).await;
    assert!(save_set.header("location").unwrap().contains("success=Opgeslagen"));
    let hero_url = t.one::<String>("SELECT value FROM app_settings WHERE key = 'hub_hero_image'", []);
    assert!(hero_url.starts_with("/media/hero/"), "{hero_url}");

    t.send("POST", "/admin/settings/footer", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "footer_newsletter=1").await;
    t.send("POST", "/admin/settings/ap", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "mode=solo").await;
    assert_eq!(t.one::<String>("SELECT value FROM app_settings WHERE key = 'ap_enabled'", []), "0");

    // SEO + MusicBrainz UUID-validatie.
    assert_eq!(t.get_with("/admin/seo", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let mbid = "123e4567-e89b-12d3-a456-426614174000";
    let seo_save = t
        .send(
            "POST",
            "/admin/seo",
            &[FORM, ("cookie", &c), ("host", "klonkt.test")],
            &format!("robots_index=1&schema_type=Organization&title_template=X&mb_artist_id={mbid}&mb_artist_name=Band"),
        )
        .await;
    assert!(seo_save.header("location").unwrap().contains("success="));
    assert_eq!(t.one::<String>("SELECT schema_type || '|' || mb_artist_id FROM sites WHERE id = 's1'", []), format!("Organization|{mbid}"));
    let mb_empty = t.get_with("/admin/seo/api/musicbrainz", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(mb_empty.status, 200);

    // Stats + exclude-ip.
    let st_p = t.get_with("/admin/stats?days=7", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(st_p.status, 200, "stats body={}", st_p.body);
    let ex = t.send("POST", "/admin/stats/exclude-ip", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "").await;
    assert_eq!(ex.status, 302);
    assert_eq!(t.one::<String>("SELECT value FROM app_settings WHERE key = 'stats_exclude_ips'", []), "203.0.113.9");

    // Updates pagina + disconnect patreon.
    assert_eq!(t.get_with("/admin/updates", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let pat_dis = t.get_with("/admin/patreon/disconnect", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(pat_dis.status, 302);

    // Paid posts encryptie zonder geheimen te lekken + partial save + disconnect.
    assert_eq!(t.get_with("/admin/paid", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let paid_save = t
        .send(
            "POST",
            "/admin/paid",
            &[FORM, ("cookie", &c), ("host", "klonkt.test")],
            "client_id=cid1&client_secret=supersecret&campaign_id=camp1&default_min_eur=4.50&patreon_url=https%3A%2F%2Fpatreon.com%2Fx",
        )
        .await;
    assert_eq!((paid_save.status.as_u16(), paid_save.header("location")), (302, Some("/admin/paid?saved=1")));
    let enc_sec = t.one::<String>("SELECT client_secret_enc FROM paid_patreon WHERE site_id = 's1'", []);
    assert!(!enc_sec.contains("supersecret") && enc_sec.split(':').count() == 3);
    let paid_get = t.get_with("/admin/paid?saved=1", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(paid_get.status, 200);
    assert!(!paid_get.body.contains("supersecret"));

    let paid_sec = "een-heel-lang-geheim-voor-cryptobox";
    let key = klonkt::paid::key_for(Some(paid_sec), &t.cfg.database_path).unwrap();
    t.send("POST", "/admin/paid", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "client_id=cid2").await;
    let enc_sec2 = t.one::<String>("SELECT client_secret_enc FROM paid_patreon WHERE site_id = 's1'", []);
    assert_ne!(enc_sec2, enc_sec);
    assert_eq!(klonkt::paid::decrypt_with(&key, &enc_sec2).as_deref(), Some("supersecret"));

    t.send("POST", "/admin/paid/disconnect", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "").await;
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM paid_patreon", []), 0);
}

#[tokio::test]
async fn admin_epk_newsletter_shows_en_push() {
    let tmp = TempDir::new();
    let db_path = tmp.0.join("db.sqlite");
    let t = TestApp::new(&[
        ("DATABASE_PATH", db_path.to_str().unwrap()),
        ("KLONKT_PREMIUM_ENABLED", "off"),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'baas', 'baas@t.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'BaasSite', 'u1', 1)", []);
    t.exec("INSERT INTO audio_tracks (id, site_id, title) VALUES ('tr1', 's1', 'Liedje')", []);
    t.exec("INSERT INTO subscribers (id, site_id, email, status, source, token) VALUES ('sub1', 's1', 'fan@t.test', 'confirmed', 'newsletter', 'tok1')", []);
    let c = login(&t, "baas").await;

    // EPK
    assert_eq!(t.get_with("/admin/epk", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let epk_p = t
        .send("POST", "/admin/epk", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "epk_bio=Bio&epk_contact=pers%40t.test&epk_tracks=tr1&epk_tracks=vreemd")
        .await;
    assert_eq!(epk_p.status, 302);
    assert_eq!(t.one::<String>("SELECT value FROM app_settings WHERE key = 'epk_tracks_s1'", []), "[\"tr1\"]");

    // Nieuwsbrief
    let nl = t.get_with("/admin/newsletter", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(nl.status, 200, "newsletter body={}", nl.body);
    let nl_send = t.send("POST", "/admin/newsletter/send", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "subject=Hoi&body=Dag").await;
    assert_eq!(nl_send.status, 200);
    assert!(nl_send.body.contains("SMTP"));

    // Shows
    assert_eq!(t.get_with("/admin/shows", &[("cookie", &c), ("host", "klonkt.test")]).await.status, 200);
    let sh_add = t
        .send("POST", "/admin/shows", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "date=2026-12-30&city=Utrecht&venue=Tivoli&ticket_url=https%3A%2F%2Ft.example")
        .await;
    assert_eq!(sh_add.status, 200);
    let sh_id = t.one::<String>("SELECT id FROM shows WHERE site_id = 's1'", []);
    t.send("POST", "/admin/shows/toggle", &[FORM, ("cookie", &c), ("host", "klonkt.test")], "enabled=1").await;
    assert_eq!(t.one::<String>("SELECT value FROM app_settings WHERE key = 'agenda_enabled'", []), "1");
    t.send("POST", &format!("/admin/shows/{sh_id}/delete"), &[FORM, ("cookie", &c), ("host", "klonkt.test")], "").await;
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM shows", []), 0);

    // Push
    let vap = t.get_with("/push/vapid", &[("host", "klonkt.test")]).await;
    assert_eq!(vap.status, 200);
    assert!(vap.json()["publicKey"].as_str().is_some_and(|s| !s.is_empty()));

    let ap = t.get_with("/admin/push", &[("cookie", &c), ("host", "klonkt.test")]).await;
    assert_eq!(ap.status, 200, "admin-push body={}", ap.body);

    let sub_body = serde_json::json!({
        "subscription": { "endpoint": "https://push.example/ep1", "keys": { "p256dh": "k1", "auth": "a1" } },
        "alerts": { "follow": 0 },
        "uaLabel": "Firefox Linux"
    }).to_string();
    let sub_r = t
        .send("POST", "/push/subscribe", &[("content-type", "application/json"), ("cookie", &c), ("host", "klonkt.test")], &sub_body)
        .await;
    assert_eq!(sub_r.status, 200);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM push_subscriptions WHERE endpoint = 'https://push.example/ep1'", []), 1);

    let al_r = t
        .send("POST", "/push/alerts", &[("content-type", "application/json"), ("cookie", &c), ("host", "klonkt.test")], r#"{"endpoint":"https://push.example/ep1","alerts":{"like":1}}"#)
        .await;
    assert_eq!(al_r.status, 200);

    let un_r = t
        .send("POST", "/push/unsubscribe", &[("content-type", "application/json"), ("cookie", &c), ("host", "klonkt.test")], r#"{"endpoint":"https://push.example/ep1"}"#)
        .await;
    assert_eq!(un_r.status, 200);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM push_subscriptions", []), 0);
}

#[tokio::test]
async fn dev_update_progress_alleen_voor_beheerder() {
    let tmp = TempDir::new();
    let path = tmp.0.join("update-status.json");
    let t = TestApp::new(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("KLONKT_DEFAULT_LANG", "nl"),
        ("KLONKT_UPDATE_STATUS", path.to_str().unwrap()),
        ("KLONKT_UPDATE_SCRIPT", "/bin/true"),
    ]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'baas', 'baas@t.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'lid', 'lid@t.test', ?, 'member')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'baas', 'BaasSite', 'u1', 1)", []);
    let url = "/admin/updates/status";
    assert_eq!(t.get_with(url, &[("host", "klonkt.test")]).await.status, 302);
    let member = login(&t, "lid").await;
    assert_eq!(t.get_with(url, &[("host", "klonkt.test"), ("cookie", &member)]).await.status, 403);
    let god = login(&t, "baas").await;
    let headers = [("host", "klonkt.test"), ("cookie", god.as_str())];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut progress = serde_json::json!({
        "phase": "building", "startedAt": now - 20, "phaseStartedAt": now - 10, "updatedAt": now,
        "phaseEstimate": 60, "totalEstimate": 120,
        "completed": ["checking", "staging", "waiting_build"],
        "durations": {"checking": 2, "staging": 65, "waiting_build": 0, "verifying": 9},
        "target": "0123456789abcdef0123456789abcdef01234567", "secret": "NOOIT-LEKKEN",
    });
    std::fs::write(&path, progress.to_string()).unwrap();
    let active = t.get_with(url, &headers).await;
    assert_eq!(active.status, 200, "{}", active.body);
    assert_eq!(active.header("cache-control"), Some("private, no-store"));
    assert!(active.body.contains("Rust bouwen") && active.body.contains("aria-current=\"step\""), "{}", active.body);
    assert!(active.body.contains("Geschatte resterende tijd") && active.body.contains("0123456789ab"), "{}", active.body);
    assert!(!active.body.contains("NOOIT-LEKKEN") && !active.body.contains("action=\"/admin/updates/run\""));
    // Stap, percentage (20 s verstreken, nog 110 s: 15%) en de gemeten duur per afgeronde stap.
    assert!(active.body.contains("Stap 4 van 8") && active.body.contains("data-ring-value>15<"), "{}", active.body);
    assert!(active.body.contains(">1m 05s<") && active.body.contains(">2s<"), "{}", active.body);
    // Alleen afgeronde stappen tonen een duur, ook als het bestand er meer noemt.
    assert!(!active.body.contains(">9s<"), "{}", active.body);
    // Loopt de fase uit over haar schatting, dan telt alleen de rest nog mee en zegt de kaart het.
    progress["phaseStartedAt"] = serde_json::json!(now - 70);
    std::fs::write(&path, progress.to_string()).unwrap();
    let overrun = t.get_with(url, &headers).await;
    assert!(overrun.body.contains("Duurt langer dan gebruikelijk") && overrun.body.contains("data-ring-value>25<"), "{}", overrun.body);
    progress["phaseStartedAt"] = serde_json::json!(now - 10);
    std::fs::write(&path, progress.to_string()).unwrap();
    let legacy_poll = t.get_with(url, &[("host", "klonkt.test"), ("cookie", god.as_str()), ("hx-request", "true")]).await;
    assert_eq!(legacy_poll.status, 200);
    assert_eq!(legacy_poll.header("hx-redirect"), Some("/admin/updates"));
    let active_poll = t.get_with(url, &[("host", "klonkt.test"), ("cookie", god.as_str()),
        ("hx-request", "true"), ("x-klonkt-updater-phase", "checking")]).await;
    assert_eq!(active_poll.header("hx-redirect"), None);
    assert!(active_poll.body.contains("Rust bouwen"));
    let page = t.get_with("/admin/updates", &headers).await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("hx-get=\"/admin/updates/status\""));
    assert!(page.body.contains("data-js=\"chrome admin-updates\""), "{}", page.body);
    progress["updatedAt"] = serde_json::json!(now - 60);
    std::fs::write(&path, progress.to_string()).unwrap();
    let stale = t.get_with(url, &headers).await;
    assert!(stale.body.contains("Updateproces onderbroken") && stale.body.contains("action=\"/admin/updates/run\""), "{}", stale.body);
    progress["phase"] = serde_json::json!("ready");
    progress["finishedAt"] = serde_json::json!(now);
    std::fs::write(&path, progress.to_string()).unwrap();
    let ready = t.get_with(url, &headers).await;
    assert!(ready.body.contains("Update voltooid") && ready.body.contains("Ververs voor de actuele versie"), "{}", ready.body);
    let ready_poll = t.get_with(url, &[("host", "klonkt.test"), ("cookie", god.as_str()),
        ("hx-request", "true"), ("x-klonkt-updater-phase", "building")]).await;
    assert_eq!(ready_poll.status, 200);
    assert_eq!(ready_poll.header("hx-redirect"), Some("/admin/updates"));
    assert_eq!(ready_poll.header("cache-control"), Some("private, no-store"));
    let next_poll = t.get_with(url, &[("host", "klonkt.test"), ("cookie", god.as_str()),
        ("hx-request", "true"), ("x-klonkt-updater-phase", "ready")]).await;
    assert_eq!(next_poll.status, 200);
    assert_eq!(next_poll.header("hx-redirect"), None);
    assert!(next_poll.body.contains("Update voltooid"));
}
