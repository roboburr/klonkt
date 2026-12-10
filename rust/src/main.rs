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
    let db = match Db::open(&cfg.database_path, cfg.public_base_url.as_deref()) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("❌ {e}");
            return ExitCode::FAILURE;
        }
    };
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = match TcpListener::bind(&addr).await {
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

    let app = klonkt::app(AppState::new(cfg, db));
    let service = ServiceExt::<Request>::into_make_service_with_connect_info::<SocketAddr>(app);
    if let Err(e) = axum::serve(listener, service).with_graceful_shutdown(shutdown()).await {
        eprintln!("❌ {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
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
