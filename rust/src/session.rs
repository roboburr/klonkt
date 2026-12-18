//! De sessie, zoals express-session 1.19 hem bijhield met de
//! SqliteSessionStore van Node (server.js, services/SqliteSessionStore.js).
//!
//! Een ingelogde bezoeker draagt de cookie `pcms.sid` (in PAP `pap.sid`) met
//! `s:<sid>.<handtekening>`: de sid, ondertekend met HMAC-SHA256 over
//! SESSION_SECRET. De inhoud staat als JSON in de tabel `sessions`, met een
//! `expiresAt`. Rust leest en schrijft precies die vorm, zodat een sessie van
//! Node in Rust geldt en omgekeerd: bij de overstap blijft iedereen ingelogd.
//!
//! De regels van express-session met `resave: false`, `saveUninitialized:
//! false` en `rolling: false`, zoals server.js hem instelde:
//!
//! - zonder geldige cookie krijgt het verzoek een nieuwe, lege sessie. Die
//!   wordt niet bewaard en geeft geen cookie, tenzij de route er iets in zet;
//! - een sessie die de route verandert, wordt bewaard en krijgt een nieuwe
//!   cookie, met een vervaldatum dertig dagen vanaf nu;
//! - een sessie die niet verandert, wordt alleen aangeraakt: in de tabel schuift
//!   `expiresAt` dertig dagen op, de cookie in de browser blijft zoals hij was;
//! - een cookie met `Secure` (in productie) gaat alleen over https. Over http
//!   bewaart de server de sessie wel, maar stuurt hij geen cookie.
//!
//! Een cookieblok dat express-session niet zelf schreef, leest Rust zo goed als
//! het gaat; de randgevallen waarin Node daar vastliep, doet Rust niet na.

use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::ap::is_truthy;
use crate::app::AppState;
use crate::config::Config;
use crate::db::DbError;
use crate::js;

/// `cookie.maxAge` uit server.js: dertig dagen, in milliseconden.
pub const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// De naam van de cookie: `pap.sid` in PAP, anders `pcms.sid`.
pub fn cookie_name(pap: bool) -> &'static str {
    if pap { "pap.sid" } else { "pcms.sid" }
}

// ── Het geheim ───────────────────────────────────────────────────────

/// SESSION_SECRET zoals server.js hem vond: uit de omgeving, anders uit
/// `.session-secret` naast de database, en anders nieuw gemaakt en daar
/// bewaard, zodat hij een herstart en een update overleeft. In productie moet
/// hij minstens 32 tekens hebben; anders weigert de server te starten.
///
/// Node en Rust op dezelfde database lezen zo hetzelfde bestand, en
/// ondertekenen dus met hetzelfde geheim.
pub fn resolve_secret(cfg: &mut Config) -> Result<(), String> {
    if cfg.session_secret.is_none() {
        let dir = match cfg.database_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => std::path::PathBuf::from("."),
        };
        let file = dir.join(".session-secret");
        let stored = std::fs::read_to_string(&file).map(|s| js::trim(&s).to_owned()).unwrap_or_default();
        if stored.is_empty() {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| format!("❌ geen toeval voor SESSION_SECRET: {e}"))?;
            let secret: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            std::fs::create_dir_all(&dir).map_err(|e| format!("❌ {}: {e}", dir.display()))?;
            write_private(&file, &secret).map_err(|e| format!("❌ {}: {e}", file.display()))?;
            println!("🔑 Generated a SESSION_SECRET (stored in {})", file.display());
            cfg.session_secret = Some(secret);
        } else {
            cfg.session_secret = Some(stored);
        }
    }
    let len = cfg.session_secret.as_deref().map_or(0, |s| s.encode_utf16().count());
    if !cfg.is_dev && len < 32 {
        return Err("❌ FATAL: SESSION_SECRET is too weak for production (set a longer, random one in .env)".into());
    }
    Ok(())
}

/// `fs.writeFileSync(f, s, { mode: 0o600 })`: de modus geldt alleen voor een
/// nieuw bestand.
fn write_private(file: &std::path::Path, s: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(file)?.write_all(s.as_bytes())
}

// ── De cookie ────────────────────────────────────────────────────────

/// HMAC-SHA256 (RFC 2104), zoals `crypto.createHmac('sha256', key)`.
pub(crate) fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// `signature.sign(val, secret)` uit cookie-signature 1.0: de waarde, een punt
/// en de HMAC in base64 zonder `=` aan het eind.
pub fn sign(val: &str, secret: &str) -> String {
    let mac = STANDARD.encode(hmac_sha256(secret.as_bytes(), val.as_bytes()));
    format!("{val}.{}", mac.trim_end_matches('='))
}

/// `signature.unsign(input, secret)`: de waarde als de handtekening klopt.
/// Zonder punt kan hij nooit kloppen, want `sign` zet er altijd een.
pub fn unsign(input: &str, secret: &str) -> Option<String> {
    let value = &input[..input.rfind('.')?];
    (sign(value, secret) == input).then(|| value.to_owned())
}

/// `cookie.parse(header)[name]` uit cookie 0.7: de eerste cookie met die naam,
/// spaties en tabs eromheen weg, aanhalingstekens eromheen weg, en
/// gedecodeerd als er een `%` in staat (lukt dat niet, dan zoals hij was).
pub fn read_cookie(header: &str, name: &str) -> Option<String> {
    let s = header;
    let len = s.len();
    if len < 2 {
        return None;
    }
    let is_space = |c: char| c == ' ' || c == '\t';
    let mut index = 0;
    loop {
        let Some(eq) = s[index..].find('=').map(|i| i + index) else { break };
        let end = s[index..].find(';').map_or(len, |i| i + index);
        if eq > end {
            index = s[..eq].rfind(';').map_or(0, |i| i + 1);
        } else {
            if s[index..eq].trim_matches(is_space) == name {
                let raw = s[eq + 1..end].trim_matches(is_space);
                let raw = match raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
                    Some(inner) => inner,
                    None if raw == "\"" => "",
                    None => raw,
                };
                return Some(if raw.contains('%') { js::decode_uri_component(raw).unwrap_or_else(|| raw.to_owned()) } else { raw.to_owned() });
            }
            index = end + 1;
        }
        if index >= len {
            break;
        }
    }
    None
}

/// De Cookie-header zoals Node hem gaf: herhaalde headers met `; ` aan elkaar,
/// en de bytes als latin1.
fn cookie_header(headers: &axum::http::HeaderMap) -> String {
    let parts: Vec<String> =
        headers.get_all(COOKIE).iter().map(|v| v.as_bytes().iter().map(|&b| b as char).collect()).collect();
    parts.join("; ")
}

/// `uid(24)` uit uid-safe: 24 toevallige bytes in base64url zonder opvulling.
fn new_sid() -> String {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).expect("het besturingssysteem geeft toeval");
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `Date.prototype.toUTCString()`.
fn utc_string(ts: jiff::Timestamp) -> String {
    ts.to_zoned(jiff::tz::TimeZone::UTC).strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// Het cookieblok in de sessie: `Cookie` uit express-session. Wat ontbrak,
/// blijft ontbreken (`None`); `expires` zonder datum is `null`.
#[derive(Clone, Debug)]
struct CookieData {
    original_max_age: Option<Value>,
    partitioned: Option<Value>,
    priority: Option<Value>,
    expires: Option<jiff::Timestamp>,
    secure: Option<Value>,
    http_only: Value,
    domain: Option<Value>,
    path: Value,
    same_site: Option<Value>,
}

impl CookieData {
    /// `new Cookie(cookieOptions)` uit server.js.
    fn fresh(secure: bool, now: jiff::Timestamp) -> Self {
        CookieData {
            original_max_age: Some(Value::from(MAX_AGE_MS)),
            partitioned: None,
            priority: None,
            expires: add_ms(now, MAX_AGE_MS as f64),
            secure: Some(Value::Bool(secure)),
            http_only: Value::Bool(true),
            domain: None,
            path: Value::from("/"),
            same_site: Some(Value::from("lax")),
        }
    }

    /// `store.createSession`: het bewaarde blok terug als Cookie.
    fn stored(c: &Value) -> Self {
        let get = |k: &str| c.as_object().and_then(|m| m.get(k)).cloned();
        CookieData {
            original_max_age: get("originalMaxAge"),
            partitioned: get("partitioned"),
            priority: get("priority"),
            expires: match get("expires") {
                Some(Value::String(s)) => js::db_date_parse(&s),
                _ => None,
            },
            secure: get("secure"),
            http_only: get("httpOnly").unwrap_or(Value::Bool(true)),
            domain: get("domain"),
            path: get("path").unwrap_or_else(|| Value::from("/")),
            same_site: get("sameSite"),
        }
    }

    /// `session.touch()`: de vervaldatum opnieuw `originalMaxAge` vanaf nu.
    fn touch(&mut self, now: jiff::Timestamp) {
        self.expires = self.original_max_age.as_ref().and_then(Value::as_f64).and_then(|ms| add_ms(now, ms));
    }

    /// `cookie.data`, in die volgorde; `undefined` valt weg.
    fn data(&self) -> Value {
        let mut m = Map::new();
        let mut put = |k: &str, v: &Option<Value>| {
            if let Some(v) = v {
                m.insert(k.into(), v.clone());
            }
        };
        put("originalMaxAge", &self.original_max_age);
        put("partitioned", &self.partitioned);
        put("priority", &self.priority);
        put("expires", &Some(self.expires.and_then(js::iso).map_or(Value::Null, Value::from)));
        put("secure", &self.secure);
        put("httpOnly", &Some(self.http_only.clone()));
        put("domain", &self.domain);
        put("path", &Some(self.path.clone()));
        put("sameSite", &self.same_site);
        Value::Object(m)
    }

    /// `cookie.serialize(name, signed, data)` uit cookie 0.7. Een waarde die
    /// cookie daar weigerde, laat Rust weg.
    fn serialize(&self, name: &str, value: &str) -> String {
        let mut out = format!("{name}={}", js::encode_uri_component(value));
        let text = |v: &Option<Value>| v.as_ref().filter(|v| is_truthy(v)).map(js::to_js_string);
        if let Some(d) = text(&self.domain) {
            out += &format!("; Domain={d}");
        }
        if let Some(p) = text(&Some(self.path.clone())) {
            out += &format!("; Path={p}");
        }
        if let Some(e) = self.expires {
            out += &format!("; Expires={}", utc_string(e));
        }
        if is_truthy(&self.http_only) {
            out += "; HttpOnly";
        }
        if self.secure.as_ref().is_some_and(is_truthy) {
            out += "; Secure";
        }
        if self.partitioned.as_ref().is_some_and(is_truthy) {
            out += "; Partitioned";
        }
        match text(&self.priority).map(|p| p.to_lowercase()).as_deref() {
            Some("low") => out += "; Priority=Low",
            Some("medium") => out += "; Priority=Medium",
            Some("high") => out += "; Priority=High",
            _ => {}
        }
        match &self.same_site {
            Some(Value::Bool(true)) => out += "; SameSite=Strict",
            Some(Value::String(s)) => match s.to_lowercase().as_str() {
                "lax" => out += "; SameSite=Lax",
                "strict" => out += "; SameSite=Strict",
                "none" => out += "; SameSite=None",
                _ => {}
            },
            _ => {}
        }
        out
    }
}

/// `new Date(Date.now() + ms)`.
fn add_ms(now: jiff::Timestamp, ms: f64) -> Option<jiff::Timestamp> {
    js::epoch_ms(now.as_millisecond() as f64 + ms)
}

// ── De sessie zelf ───────────────────────────────────────────────────

/// Namen die `new Session(req, data)` niet overneemt, omdat de sessie ze al
/// heeft (`prop in this`): eigen velden, methoden, en die van Object.
const RESERVED: &[&str] = &[
    "req",
    "id",
    "touch",
    "resetMaxAge",
    "save",
    "reload",
    "destroy",
    "regenerate",
    "constructor",
    "__proto__",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

#[derive(Clone, Debug)]
struct Sess {
    id: String,
    cookie: CookieData,
    /// De velden in hun volgorde, met `cookie` als plaatshouder op zijn plek.
    fields: Map<String, Value>,
}

impl Sess {
    /// `store.generate(req)`: een nieuwe id en een nieuwe cookie, verder leeg.
    fn generate(secure: bool, now: jiff::Timestamp) -> Self {
        let mut fields = Map::new();
        fields.insert("cookie".into(), Value::Null);
        Sess { id: new_sid(), cookie: CookieData::fresh(secure, now), fields }
    }

    /// `store.createSession(req, data)`. Zonder bruikbaar cookieblok gooide
    /// express-session een TypeError, en werd het verzoek een 500.
    fn inflate(id: &str, data: Value) -> Result<Self, String> {
        let cookie = match &data {
            Value::Object(m) => m.get("cookie"),
            _ => None,
        };
        let cookie = match cookie {
            Some(c @ (Value::Object(_) | Value::Array(_))) => CookieData::stored(c),
            None => return Err("TypeError: Cannot read properties of undefined (reading 'expires')".into()),
            Some(Value::Null) => return Err("TypeError: Cannot read properties of null (reading 'expires')".into()),
            Some(_) => return Err("TypeError: argument options must be a object".into()),
        };
        let Value::Object(map) = data else { unreachable!("alleen een object heeft een cookie") };
        let fields = map.into_iter().filter(|(k, _)| !RESERVED.contains(&k.as_str())).collect();
        Ok(Sess { id: id.to_owned(), cookie, fields })
    }

    /// `hash(sess)`: alles behalve de cookie. express-session nam er de SHA-1
    /// van; voor de vergelijking is de tekst zelf even goed.
    fn hash(&self) -> String {
        let rest: Map<String, Value> = self.fields.iter().filter(|(k, _)| *k != "cookie").map(|(k, v)| (k.clone(), v.clone())).collect();
        js::stringify(&Value::Object(rest))
    }

    /// `JSON.stringify(sess)`, wat de store bewaart.
    fn data(&self) -> String {
        let mut all = self.fields.clone();
        all.insert("cookie".into(), self.cookie.data());
        js::stringify(&Value::Object(all))
    }
}

struct SessionState {
    /// De id uit een geldige cookie, of niets.
    cookie_id: Option<String>,
    /// De sessie; `None` na `destroy`.
    sess: Option<Sess>,
    original_id: String,
    original_hash: String,
    saved_hash: Option<String>,
    /// Ids om uit de tabel te halen: Node deed dat meteen in de route, Rust
    /// doet het voor het antwoord weggaat.
    deletes: Vec<String>,
    /// `secure` van een nieuwe cookie: in productie wel, in ontwikkeling niet.
    secure: bool,
}

/// De sessie van het verzoek, voor de routes: `req.session`.
#[derive(Clone)]
pub struct Session(Arc<Mutex<SessionState>>);

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session")
    }
}

impl Session {
    fn lock(&self) -> MutexGuard<'_, SessionState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `req.session[key]`.
    pub fn get(&self, key: &str) -> Option<Value> {
        let st = self.lock();
        st.sess.as_ref().and_then(|s| if key == "cookie" { Some(s.cookie.data()) } else { s.fields.get(key).cloned() })
    }

    /// `req.sessionID`: de id uit de huidige sessie of geldige cookie.
    pub fn id(&self) -> Option<String> {
        let st = self.lock();
        st.sess.as_ref().map(|s| s.id.clone()).or_else(|| st.cookie_id.clone())
    }

    /// `req.session.user`, als die er is (en niet leeg).
    pub fn user(&self) -> Option<Value> {
        self.get("user").filter(is_truthy)
    }

    /// `req.session[key] = value`: een bestaand veld houdt zijn plek.
    pub fn set(&self, key: &str, value: Value) {
        if let Some(s) = self.lock().sess.as_mut() {
            s.fields.insert(key.to_owned(), value);
        }
    }

    /// Veld in `req.session.user` bijwerken.
    pub fn set_user_field(&self, key: &str, value: Value) {
        if let Some(s) = self.lock().sess.as_mut()
            && let Some(Value::Object(u)) = s.fields.get_mut("user")
        {
            u.insert(key.to_owned(), value);
        }
    }

    /// `delete req.session[key]`.
    pub fn remove(&self, key: &str) {
        if let Some(s) = self.lock().sess.as_mut() {
            s.fields.shift_remove(key);
        }
    }

    /// `req.session.regenerate()`: de oude sessie weg, een nieuwe lege ervoor
    /// in de plaats (tegen sessiefixatie, bij inloggen in PAP).
    pub fn regenerate(&self) {
        let mut st = self.lock();
        if let Some(old) = st.sess.take() {
            st.deletes.push(old.id);
        }
        let secure = st.secure;
        st.sess = Some(Sess::generate(secure, jiff::Timestamp::now()));
    }

    /// `req.session.destroy()`: uitloggen.
    pub fn destroy(&self) {
        let mut st = self.lock();
        if let Some(old) = st.sess.take() {
            st.deletes.push(old.id);
        }
    }

    /// Wat er aan het eind van het verzoek moet gebeuren, volgens de regels
    /// van express-session (`shouldSave`, `shouldTouch`, `shouldSetCookie`).
    fn commit(&self, name: &str, secret: &str, https: bool, now: jiff::Timestamp) -> Commit {
        let mut st = self.lock();
        let deletes = std::mem::take(&mut st.deletes);
        let (cookie_id, original_id, original_hash, saved_hash) =
            (st.cookie_id.clone(), st.original_id.clone(), st.original_hash.clone(), st.saved_hash.clone());
        let Some(sess) = st.sess.as_mut() else { return Commit { deletes, ..Commit::default() } };
        sess.cookie.touch(now);
        let hash = sess.hash();
        let modified = original_id != sess.id || original_hash != hash;
        let saved = original_id == sess.id && saved_hash.as_deref() == Some(hash.as_str());
        let from_cookie = cookie_id.as_deref() == Some(sess.id.as_str());
        let save = if saved_hash.is_none() && !from_cookie { modified } else { !saved };
        let touch = from_cookie && !save;
        let set_cookie = if from_cookie { sess.cookie.expires.is_some() && modified } else { modified };
        let secure_only = sess.cookie.secure.as_ref().is_some_and(is_truthy);
        let expires_at = sess.cookie.expires.or_else(|| add_ms(now, MAX_AGE_MS as f64)).and_then(js::iso).unwrap_or_default();
        Commit {
            deletes,
            save: save.then(|| (sess.id.clone(), sess.data(), expires_at.clone())),
            touch: touch.then(|| (sess.id.clone(), expires_at)),
            set_cookie: (set_cookie && (!secure_only || https))
                .then(|| sess.cookie.serialize(name, &format!("s:{}", sign(&sess.id, secret)))),
        }
    }
}

#[derive(Default)]
struct Commit {
    deletes: Vec<String>,
    /// sid, data, expiresAt.
    save: Option<(String, String, String)>,
    /// sid, expiresAt.
    touch: Option<(String, String)>,
    set_cookie: Option<String>,
}

impl Commit {
    fn write(&self, conn: &Connection) -> rusqlite::Result<()> {
        for sid in &self.deletes {
            conn.execute("DELETE FROM sessions WHERE sid = ?", [sid])?;
        }
        if let Some((sid, data, expires_at)) = &self.save {
            conn.execute(
                "INSERT INTO sessions (sid, data, expiresAt) VALUES (?, ?, ?) \
                 ON CONFLICT(sid) DO UPDATE SET data = excluded.data, expiresAt = excluded.expiresAt",
                [sid, data, expires_at],
            )?;
        } else if let Some((sid, expires_at)) = &self.touch {
            conn.execute("UPDATE sessions SET expiresAt = ? WHERE sid = ?", [expires_at, sid])?;
        }
        Ok(())
    }

    fn has_writes(&self) -> bool {
        !self.deletes.is_empty() || self.save.is_some() || self.touch.is_some()
    }
}

/// `store.get(sid)`: de bewaarde sessie, als hij er is en niet verlopen. Een
/// verlopen rij gaat meteen weg. `Err` is een JavaScript-fout in Node (een
/// onleesbare `data`, een cookieblok dat geen object is).
fn load(conn: &Connection, sid: &str, now: jiff::Timestamp) -> rusqlite::Result<Result<Option<Sess>, String>> {
    use rusqlite::types::Value as Sql;
    let row: Option<(Sql, Sql)> = conn
        .query_row("SELECT data, expiresAt FROM sessions WHERE sid = ?", [sid], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((data, expires_at)) = row else { return Ok(Ok(None)) };
    let gone = match &expires_at {
        Sql::Text(t) if !t.is_empty() => js::db_date_parse(t).is_some_and(|t| t <= now),
        Sql::Integer(n) if *n != 0 => *n <= now.as_millisecond(),
        Sql::Real(f) if *f != 0.0 && !f.is_nan() => *f <= now.as_millisecond() as f64,
        _ => false,
    };
    if gone {
        conn.execute("DELETE FROM sessions WHERE sid = ?", [sid])?;
        return Ok(Ok(None));
    }
    // `JSON.parse(row.data)`: een getal of null wordt eerst tekst.
    let text = match data {
        Sql::Null => "null".to_owned(),
        Sql::Integer(n) => n.to_string(),
        Sql::Real(f) => js::number_to_string(f),
        Sql::Text(t) => t,
        Sql::Blob(b) => String::from_utf8_lossy(&b).into_owned(),
    };
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return Ok(Err(format!("SyntaxError: {e}"))),
    };
    if !is_truthy(&parsed) {
        return Ok(Ok(None));
    }
    Ok(Sess::inflate(sid, parsed).map(Some))
}

/// Leest `user.id` rechtstreeks uit een geldige, onverlopen sessie in `sessions`
/// (voor WebSocket-herautorisatie in [`crate::live`]).
pub fn user_id_for_sid(conn: &Connection, sid: &str) -> Option<String> {
    let now = jiff::Timestamp::now();
    let sess = load(conn, sid, now).ok()?.ok()??;
    let user = sess.fields.get("user")?;
    if !is_truthy(user) {
        return None;
    }
    user.get("id").filter(|v| is_truthy(v)).map(js::to_js_string)
}

/// `papAccountSuspended(user.id)`: in PAP valt een geschorst account bij het
/// volgende verzoek uit zijn sessie.
fn suspended(conn: &Connection, user: &Value) -> rusqlite::Result<bool> {
    let id = match user.get("id") {
        Some(Value::String(s)) => rusqlite::types::Value::Text(s.clone()),
        Some(Value::Number(n)) => n.as_i64().map_or_else(|| rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0)), rusqlite::types::Value::Integer),
        _ => return Ok(false),
    };
    conn.query_row("SELECT 1 FROM users WHERE id = ? AND pap_suspended_at IS NOT NULL", [id], |_| Ok(()))
        .optional()
        .map(|r| r.is_some())
}

/// `endSessionsOf(userId, { keepSid })` uit `services/AccountSessions.js`:
/// wist alle sessies (behalve eventueel `keep_sid`), OAuth-tokens en OAuth-codes.
pub fn end_sessions_of(conn: &Connection, user_id: &str, keep_sid: Option<&str>) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM sessions WHERE json_valid(data) AND json_extract(data, '$.user.id') = ? AND sid IS NOT ?",
        rusqlite::params![user_id, keep_sid],
    )?;
    conn.execute("DELETE FROM oauth_tokens WHERE user_id = ?", [user_id])?;
    conn.execute("DELETE FROM oauth_codes WHERE user_id = ?", [user_id])?;
    Ok(())
}

/// De sessie-middleware van server.js, met daarna de PAP-schorsing. Hij hangt
/// om alles heen, ook om /ap/*, net als `app.use(sessionMiddleware)` in Node.
pub async fn layer(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let Some(secret) = state.cfg.session_secret.clone() else {
        let e = DbError::Js("Error: secret option required for sessions".into());
        return crate::routes::respond(&state, Err(e), &method, &headers);
    };
    let name = cookie_name(state.cfg.pap);
    let cookie_id = read_cookie(&cookie_header(&headers), name)
        .filter(|raw| !raw.is_empty())
        .and_then(|raw| raw.strip_prefix("s:").and_then(|v| unsign(v, &secret)));
    let now = jiff::Timestamp::now();
    let pap = state.cfg.pap;
    let loaded = match cookie_id.clone() {
        None => Ok(Ok((None, false))),
        Some(id) => {
            state
                .db
                .run(move |conn| {
                    Ok(match load(conn, &id, now)? {
                        Ok(Some(sess)) => {
                            let user = sess.fields.get("user").filter(|u| is_truthy(u));
                            let gone = pap && user.is_some_and(|u| suspended(conn, u).unwrap_or(false));
                            Ok((Some(sess), gone))
                        }
                        Ok(None) => Ok((None, false)),
                        Err(e) => Err(e),
                    })
                })
                .await
        }
    };
    let (sess, suspended) = match loaded {
        Ok(Ok(v)) => v,
        Ok(Err(js)) => return crate::routes::respond(&state, Err(DbError::Js(js)), &method, &headers),
        Err(e) => return crate::routes::respond(&state, Err(e), &method, &headers),
    };
    let secure = !state.cfg.is_dev;
    let sess = sess.unwrap_or_else(|| Sess::generate(secure, now));
    let hash = sess.hash();
    let st = SessionState {
        saved_hash: cookie_id.as_deref().filter(|id| *id == sess.id).map(|_| hash.clone()),
        original_id: sess.id.clone(),
        original_hash: hash,
        cookie_id,
        sess: Some(sess),
        deletes: Vec::new(),
        secure,
    };
    let session = Session(Arc::new(Mutex::new(st)));
    if suspended {
        session.regenerate();
    }
    req.extensions_mut().insert(session.clone());
    let mut res = next.run(req).await;
    // Voor de 404 van een verkeerde methode (routes::express_methods). Die
    // pagina leest de sessie alleen.
    res.extensions_mut().insert(session.clone());

    let https = crate::http::request::protocol(&state.cfg, &headers) == "https";
    let commit = session.commit(name, &secret, https, jiff::Timestamp::now());
    if commit.has_writes() {
        let set_cookie = commit.set_cookie.clone();
        let result = state.db.run(move |conn| commit.write(conn)).await;
        if let Err(e) = result {
            tracing::error!("❌ Error: sessie bewaren: {e}");
        }
        append_cookie(&mut res, set_cookie);
    } else {
        append_cookie(&mut res, commit.set_cookie);
    }
    res
}

fn append_cookie(res: &mut Response, cookie: Option<String>) {
    if let Some(v) = cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
        res.headers_mut().append(SET_COOKIE, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_zoals_rfc_4231() {
        // Testgeval 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn ondertekenen_zoals_cookie_signature() {
        // Uit Node: require('cookie-signature').sign('hello', 'tobiiscool').
        assert_eq!(sign("hello", "tobiiscool"), "hello.DGDUkGlIkCzPz+C0B064FNgHdEjox7ch8tOBGslZ5QI");
        assert_eq!(unsign("hello.DGDUkGlIkCzPz+C0B064FNgHdEjox7ch8tOBGslZ5QI", "tobiiscool").as_deref(), Some("hello"));
        assert_eq!(unsign("hello.DGDUkGlIkCzPz+C0B064FNgHdEjox7ch8tOBGslZ5QI", "luna"), None);
        assert_eq!(unsign("hello", "tobiiscool"), None);
    }

    #[test]
    fn de_cookie_uit_de_header() {
        assert_eq!(read_cookie("a=1; pcms.sid=s%3Aabc.def; b=2", "pcms.sid").as_deref(), Some("s:abc.def"));
        assert_eq!(read_cookie("pcms.sid=een; pcms.sid=twee", "pcms.sid").as_deref(), Some("een"), "de eerste telt");
        assert_eq!(read_cookie(" pcms.sid = \"x\" ", "pcms.sid").as_deref(), Some("x"));
        assert_eq!(read_cookie("pcms.sid=%E0%A4%A", "pcms.sid").as_deref(), Some("%E0%A4%A"), "onleesbaar blijft rauw");
        assert_eq!(read_cookie("los; pcms.sid=1", "pcms.sid").as_deref(), Some("1"));
        assert_eq!(read_cookie("a", "a"), None);
        assert_eq!(read_cookie("pcms.sid=", "pcms.sid").as_deref(), Some(""));
    }

    #[test]
    fn een_nieuwe_cookie_zoals_express_session_hem_schrijft() {
        let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();
        let c = CookieData::fresh(false, now);
        assert_eq!(
            js::stringify(&c.data()),
            r#"{"originalMaxAge":2592000000,"expires":"2027-02-14T08:00:00.000Z","secure":false,"httpOnly":true,"path":"/","sameSite":"lax"}"#
        );
        assert_eq!(
            CookieData::fresh(true, now).serialize("pcms.sid", "s:abc.d+f/g"),
            "pcms.sid=s%3Aabc.d%2Bf%2Fg; Path=/; Expires=Sun, 14 Feb 2027 08:00:00 GMT; HttpOnly; Secure; SameSite=Lax"
        );
    }

    #[test]
    fn een_bewaarde_sessie_komt_terug_zoals_hij_was() {
        let data = r#"{"cookie":{"originalMaxAge":2592000000,"expires":"2027-01-01T00:00:00.000Z","secure":false,"httpOnly":true,"path":"/","sameSite":"lax"},"user":{"id":"u1","role":"god"},"save":1}"#;
        let s = Sess::inflate("sid", serde_json::from_str(data).unwrap()).unwrap();
        assert_eq!(s.data(), data.replace(r#","save":1"#, ""), "een veld dat de sessie zelf heeft, valt weg");
        assert_eq!(s.hash(), r#"{"user":{"id":"u1","role":"god"}}"#);
        assert!(Sess::inflate("sid", serde_json::json!({ "user": 1 })).is_err());
        assert!(Sess::inflate("sid", serde_json::json!({ "cookie": "x" })).is_err());
        assert!(Sess::inflate("sid", serde_json::json!([1])).is_err());
    }
}
