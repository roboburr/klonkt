//! Een Klonkt in de toetsen: een echte SQLite-file met het schema dat Node
//! aanmaakt (tests/fixtures/schema.sql, uit rust/tools/dump-schema.mjs), en de
//! app er bovenop, aangesproken zonder netwerk.
#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use klonkt::{App, AppState, Config, Db};
use rusqlite::params;
use tower::ServiceExt;

pub const SCHEMA: &str = include_str!("../fixtures/schema.sql");

/// Het sessiegeheim van de toetsen.
pub const SECRET: &str = "toetsgeheim-toetsgeheim-toetsgeheim";

/// Een databasefile die na de toets weer verdwijnt, met zijn WAL-bestanden.
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
        }
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// De instelcode van de toetsen (`KLONKT_SETUP_CODE`).
#[allow(dead_code)]
pub const SETUP_CODE: &str = "toets-instelcode";

/// Een nieuwe database met het Node-schema erin.
pub fn fresh_db() -> (Db, Arc<TempFile>) {
    let file = fresh_file();
    (Db::open(&file.0, None).expect("database openen"), file)
}

/// Een nieuwe databasefile met het Node-schema erin, nog niet geopend.
pub fn fresh_file() -> Arc<TempFile> {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-{}-{n}.sqlite", std::process::id()));
    let file = Arc::new(TempFile(path.clone()));
    let conn = rusqlite::Connection::open(&path).expect("database aanmaken");
    // In één transactie: anders is elke CREATE een eigen fsync, en dat kost
    // seconden per toets.
    conn.execute_batch(&format!("BEGIN;\n{SCHEMA}\nCOMMIT;")).expect("het Node-schema laden");
    drop(conn);
    file
}

/// Instellingen zoals de server ze uit de omgeving zou lezen. De lay-outpakketten
/// komen uit de repo, want `cargo test` draait in rust/ en niet in de wortel.
pub fn config(env: &[(&str, &str)]) -> Config {
    let mut map: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    map.entry("THEMES_DIR".into()).or_insert_with(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../src/themes").into());
    map.entry("ASSETS_DIR".into()).or_insert_with(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../src/assets").into());
    // Wat main bij het starten uit .session-secret zou lezen.
    map.entry("SESSION_SECRET".into()).or_insert_with(|| SECRET.into());
    // Zoals de Node-toetsen: een vaste instelcode, dan schrijft geen toets een
    // `.setup-code` (shaer-jrnb). Een lege waarde zet hem uit.
    map.entry("KLONKT_SETUP_CODE".into()).or_insert_with(|| SETUP_CODE.into());
    Config::from_lookup(|k| map.get(k).cloned())
}

pub struct TestApp {
    pub db: Db,
    pub cfg: Config,
    pub app: App,
    _file: Arc<TempFile>,
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
    pub bytes: Vec<u8>,
}

impl TestResponse {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("geen JSON ({e}): {}", self.body))
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// De foutmelding die een formulierpagina toont (`alert-error`, of
    /// `pap-error` bij het aanmelden), zonder de HTML-escapes.
    pub fn alert(&self) -> Option<String> {
        let at = ["class=\"alert alert-error\"", "class=\"pap-error\""].iter().find_map(|m| self.body.find(m))?;
        let start = at + self.body[at..].find('>')? + 1;
        let text = &self.body[start..start + self.body[start..].find('<')?];
        Some(text.replace("&#39;", "'").replace("&#34;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    }

    /// Of dit de pagina met het formulier naar `action` is.
    pub fn form(&self, action: &str) -> bool {
        self.body.contains("<!DOCTYPE html>") && self.body.contains(&format!("<form method=\"post\" action=\"{action}\""))
    }
}

impl TestApp {
    pub fn new(env: &[(&str, &str)]) -> TestApp {
        TestApp::on(fresh_file(), env)
    }

    fn on(file: Arc<TempFile>, env: &[(&str, &str)]) -> TestApp {
        let cfg = config(env);
        let db = Db::open(&file.0, cfg.public_base_url.as_deref()).expect("database openen");
        let app = klonkt::app(AppState::new(cfg.clone(), db.clone()));
        TestApp { db, cfg, app, _file: file }
    }

    /// Dezelfde database met andere instellingen, alsof de server anders gestart is.
    pub fn restart(&self, env: &[(&str, &str)]) -> TestApp {
        TestApp::on(self._file.clone(), env)
    }

    pub fn exec(&self, sql: &str, args: impl rusqlite::Params) {
        self.db.conn().unwrap().execute(sql, args).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    pub fn user(&self, id: &str, role: &str) {
        self.exec(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)",
            params![id, id, format!("{id}@t"), "x", role],
        );
    }

    /// Een site van `u1`. `created_at` expliciet: de terugval naar de oudste site
    /// is anders een gok tussen twee rijen uit dezelfde seconde.
    pub fn site(&self, id: &str, slug: &str, primary: bool, created_at: &str) {
        self.exec(
            "INSERT INTO sites (id, slug, title, owner_id, is_primary, created_at) VALUES (?,?,?,?,?,?)",
            params![id, slug, slug, "u1", primary as i64, created_at],
        );
    }

    pub async fn request(&self, req: Request<Body>) -> TestResponse {
        let res = self.app.clone().oneshot(req).await.expect("de app antwoordt altijd");
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.expect("body").to_bytes().to_vec();
        TestResponse { status, headers, body: String::from_utf8_lossy(&bytes).into_owned(), bytes }
    }

    pub async fn get_with(&self, uri: &str, headers: &[(&str, &str)]) -> TestResponse {
        let mut b = Request::builder().uri(uri);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let mut req = b.body(Body::empty()).unwrap();
        let peer: SocketAddr = "203.0.113.9:40000".parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        self.request(req).await
    }

    /// Een verzoek met methode, headers en body, van hetzelfde adres als `get_with`.
    pub async fn send(&self, method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> TestResponse {
        let mut b = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let mut req = b.body(Body::from(body.to_owned())).unwrap();
        let peer: SocketAddr = "203.0.113.9:40000".parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        self.request(req).await
    }

    pub async fn get(&self, uri: &str) -> TestResponse {
        self.get_with(uri, &[]).await
    }
}

/// `encodeURIComponent` voor een queryparameter in een toets.
pub fn enc(s: &str) -> String {
    klonkt::js::encode_uri_component(s)
}

/// `geheim`, gehasht door bcryptjs zoals Node dat doet (kost 4, voor de snelheid).
pub const HASH: &str = "$2a$04$EDVVAL4p4RbhuNEPz66kJ.YkZzJgC.VtvoX/4R4qm6yMpA5.3mP.6";

/// Een formulier, zoals een browser het stuurt.
pub const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");

/// `naam=waarde` uit de Set-Cookie, om terug te sturen.
pub fn cookie(r: &TestResponse) -> String {
    let c = r.header("set-cookie").unwrap_or_else(|| panic!("geen cookie: {} {:?} {}", r.status, r.headers, r.body));
    c.split(';').next().unwrap().to_owned()
}

/// De sid in zo'n cookie.
pub fn sid(cookie: &str) -> String {
    let v = klonkt::js::decode_uri_component(cookie.split_once('=').unwrap().1).unwrap();
    let signed = v.strip_prefix("s:").unwrap();
    signed[..signed.rfind('.').unwrap()].to_owned()
}

impl TestApp {
    /// De sessie bij een cookie, zoals hij in de tabel staat.
    pub fn session(&self, cookie: &str) -> Option<serde_json::Value> {
        self.db
            .conn()
            .unwrap()
            .query_row("SELECT data FROM sessions WHERE sid = ?", [sid(cookie)], |r| r.get::<_, String>(0))
            .ok()
            .map(|d| serde_json::from_str(&d).unwrap())
    }

    /// Eén waarde uit de database.
    pub fn one<T: rusqlite::types::FromSql>(&self, sql: &str, args: impl rusqlite::Params) -> T {
        self.db.conn().unwrap().query_row(sql, args, |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }
}
