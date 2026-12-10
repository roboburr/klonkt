//! TIJDELIJK: plaatshouder tot de port van de premium- en audiopagina's
//! (/pers, /nieuwsbrief, /downloads, /download/:id, /links, /embed, /shows)
//! binnen is.

use axum::response::Response;

use crate::app::AppState;
use crate::render::PageRequest;

/// De routes van epk.js, newsletter.js, download.js, linkbio.js, embed.js en
/// shows.js: `Some` voor een verzoek dat daar hoort, anders `None`.
pub async fn handle(_state: &AppState, _page: &PageRequest) -> Option<Response> {
    None
}
