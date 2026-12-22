//! De gedeelde toestand voor ActivityPub-transport.

use std::sync::Arc;
use klonkt_config::Config;
use klonkt_storage::db::Db;
use klonkt_presentation::themes::Themes;
use crate::ap::key_cache::ActorKeyCache;

#[derive(Clone)]
pub struct TransportState {
    pub cfg: Arc<Config>,
    pub db: Db,
    pub themes: Arc<Themes>,
    pub key_cache: Arc<ActorKeyCache>,
}

impl TransportState {
    pub fn new(cfg: Config, db: Db) -> Self {
        let themes = Arc::new(Themes::new(cfg.themes_dir.clone()));
        Self {
            cfg: Arc::new(cfg),
            db,
            themes,
            key_cache: Arc::new(ActorKeyCache::new()),
        }
    }
}
