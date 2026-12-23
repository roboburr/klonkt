//! De server starten: instellingen uit de omgeving (en `.env`), de database
//! openen, luisteren.

use std::net::SocketAddr;
use std::process::ExitCode;

use axum::ServiceExt;
use axum::extract::Request;
use klonkt::{AppState, Config, Db};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    // Net als `import 'dotenv/config'`: een .env in de werkmap vult aan wat de
    // omgeving niet al zegt.
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let mut cfg = Config::from_env();
    // Voor de database, zoals in server.js: het geheim ligt naast hem.
    if let Err(e) = klonkt::session::resolve_secret(&mut cfg) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    let db = match Db::open_or_init(&cfg.database_path, cfg.public_base_url.as_deref(), cfg.pap) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("❌ {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Ok(conn) = db.conn() {
        let rep = klonkt::ap::reactions::migrate_reactions(&conn, false, false);
        if !rep.overgeslagen && (rep.hersleuteld > 0 || rep.aangevuld > 0 || rep.reacties > 0) {
            println!(
                "   Reacties gemigreerd: {} hersleuteld, {} aangevuld, {} uit reacties",
                rep.hersleuteld, rep.aangevuld, rep.reacties
            );
        }
        let tagged = klonkt::schema::migrate_hashtag_tags(&conn);
        if tagged > 0 {
            println!("   Hashtags als tags aangevuld op {tagged} post(s)");
        }
        if let Some((_, slug)) = klonkt::schema::ensure_primary_site(&conn, cfg.public_base_url.as_deref()) {
            println!("   Standaard-site '{slug}' aangemaakt");
        }
    }
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = match listen(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("❌ kan niet luisteren op {addr}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let base = cfg.public_base_url.clone().map(|b| b.trim_end_matches('/').to_owned());
    println!();
    println!("🦀 Klonkt (Rust)");
    match &base {
        Some(b) => println!("   {b}\n   (bound to {addr})"),
        None => println!("   http://localhost:{}", cfg.port),
    }
    println!("   Database: {}", cfg.database_path.display());
    println!("   Mode: {}", if cfg.is_dev { "development" } else { "PRODUCTION" });
    println!();
    // Zolang er geen account is: de link met de instelcode (shaer-jrnb).
    if let Ok(conn) = db.conn() {
        let shown = base.clone().unwrap_or_else(|| format!("http://localhost:{}", cfg.port));
        klonkt::setup_code::announce(&conn, &cfg, &shown);
    }

    let state = AppState::new(cfg, db);
    if std::env::var("KLONKT_NO_BG").as_deref() != Ok("1") {
        klonkt::background::start_all(state.clone());
    }
    let app = klonkt::app(state);
    let service = ServiceExt::<Request>::into_make_service_with_connect_info::<SocketAddr>(app);
    if let Err(e) = axum::serve(listener, service).with_graceful_shutdown(shutdown()).await {
        eprintln!("❌ {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn listen(addr: &str) -> std::io::Result<TcpListener> {
    #[cfg(target_os = "linux")]
    if std::env::var("LISTEN_PID").ok().and_then(|v| v.parse::<u32>().ok()) == Some(std::process::id()) {
        use std::os::fd::FromRawFd;
        use std::io::{Error, ErrorKind};

        let count = std::env::var("LISTEN_FDS").ok().and_then(|v| v.parse::<u32>().ok());
        if count == Some(1) {
            // systemd geeft luisterdescriptors vanaf fd 3 door. Controleer
            // dat deze descriptor bestaat en daadwerkelijk luistert voordat
            // het eigendom ervan wordt overgenomen.
            let fd = 3;
            let mut accepting: libc::c_int = 0;
            let mut size = std::mem::size_of_val(&accepting) as libc::socklen_t;
            // SAFETY: de pointers verwijzen naar lokale waarden met de
            // juiste grootte. De descriptor wordt door systemd aangeleverd.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if flags < 0 || unsafe {
                libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_ACCEPTCONN,
                    (&mut accepting as *mut libc::c_int).cast(), &mut size)
            } < 0 || accepting != 1 {
                return Err(Error::new(ErrorKind::InvalidInput, "systemd gaf geen geldige luistersocket door"));
            }
            // SAFETY: de descriptor is open en eigendom van dit proces.
            // Geef hem niet door aan kindprocessen zoals ffmpeg.
            if unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
                return Err(Error::last_os_error());
            }
            // SAFETY: de luisterdescriptor is hierboven gevalideerd en wordt
            // vanaf nu uitsluitend door deze TcpListener beheerd.
            let listener = unsafe { std::net::TcpListener::from_raw_fd(fd) };
            listener.set_nonblocking(true)?;
            return TcpListener::from_std(listener);
        } else if count != Some(0) {
            return Err(Error::new(ErrorKind::InvalidInput, "Klonkt verwacht één systemd-luistersocket"));
        }
    }
    TcpListener::bind(addr).await
}

/// Stoppen op Ctrl-C of SIGTERM (pm2 en systemd sturen die), na de lopende verzoeken.
async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}
