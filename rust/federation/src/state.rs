//! De gedeelde toestand voor ActivityPub.

use std::sync::Arc;
use klonkt_config::Config;
use klonkt_storage::db::Db;
use klonkt_ap_transport::TransportState;
use crate::ap::{inbox, guardianship, following, publish};

#[derive(Clone)]
pub struct FederationState {
    pub transport: TransportState,
    pub delivery_lock: Arc<tokio::sync::Mutex<()>>,
    pub inbox_state: Arc<inbox::InboxState>,
    pub doors: Arc<guardianship::DoorState>,
    pub display_refresh: Arc<following::DisplayRefreshState>,
    pub publish: Arc<publish::PublishState>,
}

impl FederationState {
    pub fn new(cfg: Config, db: Db) -> Self {
        Self {
            transport: TransportState::new(cfg, db),
            delivery_lock: Arc::new(tokio::sync::Mutex::new(())),
            inbox_state: Arc::new(inbox::InboxState::default()),
            doors: Arc::new(guardianship::DoorState::default()),
            display_refresh: Arc::new(following::DisplayRefreshState::default()),
            publish: Arc::new(publish::PublishState::default()),
        }
    }
}

impl std::ops::Deref for FederationState {
    type Target = TransportState;

    fn deref(&self) -> &Self::Target {
        &self.transport
    }
}
