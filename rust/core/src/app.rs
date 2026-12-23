//! De gedeelde applicatietoestand.

use std::sync::Arc;
use crate::config::Config;
use crate::db::Db;
use crate::http::rate_limit::RateLimiter;
use crate::routes;
use klonkt_federation::FederationState;

#[derive(Clone)]
pub struct AppState {
    pub federation: FederationState,
    pub ap_read_limiter: Arc<RateLimiter>,
    pub login_limiter: Arc<RateLimiter>,
    pub register_limiter: Arc<RateLimiter>,
    pub reset_limiter: Arc<RateLimiter>,
    /// Font voor de og-kaarten (`og.rs`), één keer geladen per AppState.
    pub og_fonts: Arc<routes::og::FontCache>,
    /// Rate limiter voor `POST /magic` (`owaMagicLimiter`, 20/uur per site-slug).
    pub owa_magic_limiter: Arc<RateLimiter>,
    /// Rate limiter voor `POST /ap/users/:slug/inbox` en `/ap/inbox` (`apInboxLimiter`, 120/min).
    pub ap_inbox_limiter: Arc<RateLimiter>,
    /// Rate limiter voor `POST /account/delete` (`accountDeletionLimiter`, 5/15m).
    pub account_deletion_limiter: Arc<RateLimiter>,
    /// Actieve archiefdownloads per site-slug (`MemberDownload.js`).
    pub export_running: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    /// Lopende accountverwijderingen per user-id (`PapDeparture.js`).
    pub departure_busy: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    /// De templates (view.rs); in ontwikkeling ziet een render een gewijzigd
    /// bestand meteen.
    pub views: Arc<minijinja::Environment<'static>>,
    /// Het omzetten van eigen video's (`VideoConverter.js`): een tegelijk.
    pub video_queue: Arc<crate::video_converter::VideoQueue>,
}

impl AppState {
    pub fn new(cfg: Config, db: Db) -> Self {
        let og_fonts = Arc::new(routes::og::FontCache::new(cfg.assets_dir.clone()));
        crate::assets::init(&cfg.assets_dir);
        let views = Arc::new(crate::view::environment(&cfg.templates_dir, cfg.is_dev));
        // Zodat ook wie alleen een Connection heeft (buildNote) de video's vindt.
        if let Ok(conn) = db.conn()
            && let Some(path) = conn.path().filter(|p| !p.is_empty())
        {
            klonkt_storage::videos::register_root(std::path::Path::new(path), &cfg.video_path);
        }
        AppState {
            federation: FederationState::new(cfg, db),
            ap_read_limiter: Arc::new(RateLimiter::ap_read()),
            ap_inbox_limiter: Arc::new(RateLimiter::ap_inbox()),
            login_limiter: Arc::new(RateLimiter::login()),
            register_limiter: Arc::new(RateLimiter::register()),
            reset_limiter: Arc::new(RateLimiter::reset()),
            owa_magic_limiter: Arc::new(RateLimiter::owa_magic()),
            account_deletion_limiter: Arc::new(RateLimiter::account_deletion()),
            export_running: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
            departure_busy: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
            og_fonts,
            views,
            video_queue: Arc::default(),
        }
    }
}

impl std::ops::Deref for AppState {
    type Target = FederationState;

    fn deref(&self) -> &Self::Target {
        &self.federation
    }
}
