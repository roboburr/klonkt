//! De SQLite-database: dezelfde file en dezelfde pragma's als
//! src/config/database.js.
//!
//! Het schema is (nog) van Node. Deze server maakt en migreert geen tabellen; hij
//! weigert te starten op een database zonder Klonkt-schema, in plaats van half te
//! werken. Het schema naar Rust halen is een eigen stap in docs/rust-rewrite.md.
//!
//! rusqlite is synchroon, net als better-sqlite3. De route-logica draait daarom
//! als gewone functie op een `&Connection`, in `spawn_blocking`, en de SQL uit de
//! Node-code kan bijna letterlijk mee.

use std::fmt;
use std::path::Path;

use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;

pub type Pool = r2d2::Pool<SqliteConnectionManager>;
pub type PooledConnection = r2d2::PooledConnection<SqliteConnectionManager>;

#[derive(Debug)]
pub enum DbError {
    Pool(r2d2::Error),
    Sqlite(rusqlite::Error),
    /// De database bestaat, maar Node heeft er (nog) geen schema in gezet.
    NoSchema(String),
    /// De blokkerende taak is weggevallen (paniek of afsluiten).
    Join(String),
    /// Een fout die in Node een JavaScript-exceptie was (`TypeError`, een
    /// mislukte `JSON.parse`): ook die werd de foutpagina met een 500.
    Js(String),
}

/// Een waarde uit een body als parameter voor better-sqlite3: tekst gaat
/// erin, een getal als REAL (zo bond better-sqlite3 elk JavaScript-getal, dus
/// in een TEXT-kolom wordt 12345 de tekst `12345.0`), een array van één wordt
/// die ene waarde (better-sqlite3 spreidde een array uit over de vraagtekens).
/// De rest gooide een fout.
pub fn bind_js(v: &serde_json::Value) -> Result<rusqlite::types::Value, String> {
    use rusqlite::types::Value as Sql;
    use serde_json::Value;
    match v {
        Value::Null => Ok(Sql::Null),
        Value::String(s) => Ok(Sql::Text(s.clone())),
        Value::Number(n) => Ok(Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::Array(a) if a.is_empty() => Err("RangeError: Too few parameter values were provided".into()),
        Value::Array(a) if a.len() == 1 && !a[0].is_array() => bind_js(&a[0]),
        Value::Array(_) => Err("RangeError: Too many parameter values were provided".into()),
        _ => Err("TypeError: SQLite3 can only bind numbers, strings, bigints, buffers, and null".into()),
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Pool(e) => write!(f, "databasepool: {e}"),
            DbError::Sqlite(e) => write!(f, "sqlite: {e}"),
            DbError::NoSchema(p) => write!(
                f,
                "{p} heeft geen Klonkt-schema. Het schema is nog van de Node-server: \
                 start die één keer op deze database (npm start), of geef DATABASE_PATH \
                 van een bestaande installatie."
            ),
            DbError::Join(e) => write!(f, "databasetaak: {e}"),
            DbError::Js(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for DbError {}

impl From<r2d2::Error> for DbError {
    fn from(e: r2d2::Error) -> Self {
        DbError::Pool(e)
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sqlite(e)
    }
}

/// Dezelfde pragma's als database.js, op elke verbinding uit de pool, en de
/// SQL-functies die Node erbij registreerde.
///
/// WAL plus een busy_timeout is wat twee processen op één database veilig
/// maakt: tijdens de overgang kunnen Node en Rust naast elkaar op dezelfde file
/// draaien, en een korte schrijfvergrendeling wacht dan in plaats van te falen.
fn init_connection(conn: &mut Connection, public_base_url: Option<&str>) -> rusqlite::Result<()> {
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // `db.function('pap_local_actor_slug', localActorSlug)` uit
    // services/PapAccounts.js: de PAP-filters vragen in SQL of een actor-uri
    // van een eigen site is.
    let base = public_base_url.map(str::to_owned);
    conn.create_scalar_function("pap_local_actor_slug", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Text(t) => crate::sites::local_actor_slug(base.as_deref(), &String::from_utf8_lossy(t)),
            _ => None,
        })
    })?;
    Ok(())
}

#[derive(Clone)]
pub struct Db {
    pool: Pool,
}

impl Db {
    /// Open de database op `path`. Faalt als er geen Klonkt-schema in staat.
    /// `public_base_url` is PUBLIC_BASE_URL, voor de SQL-functie die een
    /// actor-uri aan een eigen site koppelt.
    pub fn open(path: &Path, public_base_url: Option<&str>) -> Result<Db, DbError> {
        let base = public_base_url.map(str::to_owned);
        let manager = SqliteConnectionManager::file(path).with_init(move |c| init_connection(c, base.as_deref()));
        let pool = r2d2::Pool::builder().max_size(8).build(manager)?;
        let db = Db { pool };
        if !db.has_schema()? {
            return Err(DbError::NoSchema(path.display().to_string()));
        }
        Ok(db)
    }

    /// Open de database op `path`, maak de bovenliggende map aan als die mist
    /// en voer het Klonkt-schema en de additieve migraties uit (`stap 8`).
    pub fn open_or_init(path: &Path, public_base_url: Option<&str>, pap: bool) -> Result<Db, DbError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| DbError::Js(format!("kan databasemap niet aanmaken: {e}")))?;
        }
        let base = public_base_url.map(str::to_owned);
        let manager = SqliteConnectionManager::file(path).with_init(move |c| init_connection(c, base.as_deref()));
        let pool = r2d2::Pool::builder().max_size(8).build(manager)?;
        let db = Db { pool };
        {
            let conn = db.conn()?;
            crate::schema::initialize_database(&conn, pap)?;
        }
        Ok(db)
    }

    fn has_schema(&self) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('users', 'sites')",
            [],
            |r| r.get(0),
        )?;
        Ok(n == 2)
    }

    /// Een verbinding uit de pool, blokkerend. Voor opstarten, toetsen en scripts;
    /// routes gebruiken [`Db::run`].
    pub fn conn(&self) -> Result<PooledConnection, DbError> {
        Ok(self.pool.get()?)
    }

    /// Draai `f` op een verbinding uit de pool, buiten de async-draden.
    pub async fn run<T, F>(&self, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let pool = self.pool.clone();
        tokio::task::spawn_blocking(move || {
            let conn = pool.get()?;
            Ok(f(&conn)?)
        })
        .await
        .map_err(|e| DbError::Join(e.to_string()))?
    }
}

/// Een JSON-waarde als parameter, zoals better-sqlite3 hem bond (een getal als
/// REAL); wat niet te binden is, wordt NULL.
pub fn bind_optional_js(v: Option<&serde_json::Value>) -> rusqlite::types::Value {
    v.and_then(|v| bind_js(v).ok()).unwrap_or(rusqlite::types::Value::Null)
}
