//! De app: gedeelde toestand en de router, in de volgorde van src/server.js.

use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::middleware::from_fn_with_state;
use axum::routing::{any, get, post};
use tower::Layer;
use tower::util::{MapRequest, MapRequestLayer};

use crate::config::Config;
use crate::db::Db;
use crate::http::normalize_path;
use crate::http::rate_limit::RateLimiter;
use crate::http::security::security_headers;
use crate::routes::{self, actor, ap_extra, auth, guard, inbox, music, nodeinfo, notes, outbox, owa, pages, reset, signup, webfinger};
use crate::session;
use crate::themes::Themes;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: Db,
    pub ap_read_limiter: Arc<RateLimiter>,
    pub login_limiter: Arc<RateLimiter>,
    pub register_limiter: Arc<RateLimiter>,
    pub reset_limiter: Arc<RateLimiter>,
    pub themes: Arc<Themes>,
    /// Font voor de og-kaarten (`og.rs`), één keer geladen per AppState.
    pub og_fonts: Arc<routes::og::FontCache>,
    /// Rate limiter voor `POST /magic` (`owaMagicLimiter`, 20/uur per site-slug).
    pub owa_magic_limiter: Arc<RateLimiter>,
    /// Rate limiter voor `POST /ap/users/:slug/inbox` en `/ap/inbox` (`apInboxLimiter`, 120/min).
    pub ap_inbox_limiter: Arc<RateLimiter>,
    /// Cache van publieke sleutels per remote actor (`ap/key_cache.rs`).
    pub key_cache: Arc<crate::ap::key_cache::ActorKeyCache>,
    /// Re-entrancy lock voor de bezorgwachtrij (`ap/delivery.rs`).
    pub delivery_lock: Arc<tokio::sync::Mutex<()>>,
    /// Budget en herhaalcache voor inkomende doorgestuurde notes (`ap/inbox.rs`).
    pub inbox_state: Arc<crate::ap::inbox::InboxState>,
    /// In-geheugen deurstatus en guardian-cache (`ap/guardianship.rs`).
    pub doors: Arc<crate::ap::guardianship::DoorState>,
    /// Throttles voor profielverversing (`ap/following.rs`).
    pub display_refresh: Arc<crate::ap::following::DisplayRefreshState>,
    /// Pin-resync-serialisatie en thread-view-cache (`ap/publish.rs`).
    pub publish: Arc<crate::ap::publish::PublishState>,
    /// De templates (view.rs); in ontwikkeling ziet een render een gewijzigd
    /// bestand meteen.
    pub views: Arc<minijinja::Environment<'static>>,
}

impl AppState {
    pub fn new(cfg: Config, db: Db) -> Self {
        let themes = Arc::new(Themes::new(cfg.themes_dir.clone()));
        let og_fonts = Arc::new(routes::og::FontCache::new(cfg.assets_dir.clone()));
        let key_cache = Arc::new(crate::ap::key_cache::ActorKeyCache::new());
        let delivery_lock = Arc::new(tokio::sync::Mutex::new(()));
        let views = Arc::new(crate::view::environment(&cfg.templates_dir, cfg.is_dev));
        AppState {
            cfg: Arc::new(cfg),
            db,
            ap_read_limiter: Arc::new(RateLimiter::ap_read()),
            ap_inbox_limiter: Arc::new(RateLimiter::ap_inbox()),
            login_limiter: Arc::new(RateLimiter::login()),
            register_limiter: Arc::new(RateLimiter::register()),
            reset_limiter: Arc::new(RateLimiter::reset()),
            owa_magic_limiter: Arc::new(RateLimiter::owa_magic()),
            themes,
            og_fonts,
            key_cache,
            delivery_lock,
            inbox_state: Arc::new(crate::ap::inbox::InboxState::default()),
            doors: Arc::new(crate::ap::guardianship::DoorState::default()),
            display_refresh: Arc::new(crate::ap::following::DisplayRefreshState::default()),
            publish: Arc::new(crate::ap::publish::PublishState::default()),
            views,
        }
    }
}

/// De routes, met de middleware van server.js eromheen. Lagen in axum draaien
/// van buiten naar binnen in omgekeerde volgorde van `.layer`: eerst de
/// beveiligingsheaders (helmet), dan de sessie, dan de ActivityPub-poort
/// (federatie aan, rate limit), dan de poort op `/ap/users/:slug` (bearer en
/// scope), dan wat een verkeerde methode op een bestaand pad doorgeeft aan de
/// rest van de app (`guard::fall_through`), dan de route. Om het geheel zit de
/// vertaling van axums 405 naar wat Express deed.
///
/// De routes staan in twee groepen, zoals in server.js: eerst de federatie en
/// de routes van OpenWebAuth, dan de middleware die `?owt=` inwisselt, dan de
/// rest van de app (en de terugval). Een GET op een ActivityPub-route raakt
/// `?owt=` dus niet aan; een GET op alles daarna wel.
pub fn router(state: AppState) -> Router {
    let rest = Router::new()
        // Inloggen en accounts (routes/auth.js), voor zover het zonder pagina kan.
        .route("/auth/login", get(auth::login_page).post(auth::login))
        .route("/auth/admin", get(auth::admin_page))
        .route("/auth/register", get(auth::register_page).post(signup::register))
        .route("/auth/enroll", get(signup::enroll_page).post(signup::enroll))
        .route("/auth/reset-request", get(auth::reset_request_page).post(reset::request))
        .route("/auth/reset/{token}", get(reset::page).post(reset::apply))
        .route("/auth/logout", get(auth::logout).post(auth::logout))
        .fallback(pages::fallback)
        .layer(from_fn_with_state(state.clone(), owa::redeem));
    let routes = Router::new()
        // ActivityPub: ontdekken (routes/activitypub.js).
        .route("/.well-known/host-meta", get(webfinger::host_meta))
        .route("/.well-known/host-meta.json", get(webfinger::host_meta_json))
        .route("/.well-known/webfinger", get(webfinger::webfinger))
        .route("/.well-known/nodeinfo", get(nodeinfo::discovery))
        .route("/nodeinfo/2.1", get(nodeinfo::nodeinfo))
        // ActivityPub: de actor en zijn collecties.
        .route("/ap/users/{slug}", get(actor::actor))
        .route("/ap/users/{slug}/followers", get(actor::followers))
        .route("/ap/users/{slug}/following", get(actor::following))
        .route("/ap/users/{slug}/outbox", get(outbox::outbox))
        .route("/ap/users/{slug}/featured", get(notes::featured))
        .route("/ap/users/{slug}/follow", get(ap_extra::follow_page))
        .route("/ap/users/{slug}/follow-qr.png", get(ap_extra::follow_qr))
        .route("/ap/users/{slug}/door", get(ap_extra::door_get))
        .route("/ap/users/{slug}/migration", get(ap_extra::migration))
        .route("/ap/users/{slug}/moves", get(ap_extra::moves))
        // ActivityPub: de muziek.
        .route("/ap/users/{slug}/playlists", get(music::playlists))
        .route("/ap/users/{slug}/tracks", get(music::tracks))
        .route("/ap/users/{slug}/library", get(music::library))
        .route("/ap/users/{slug}/library/followers", get(music::library_followers))
        .route("/ap/users/{slug}/tracks/{id}", get(music::track))
        .route("/ap/users/{slug}/posts/{id}/tracks", get(music::post_tracks))
        .route("/ap/users/{slug}/playlists/{id}", get(music::playlist))
        // ActivityPub: de berichten en inboxen.
        .route("/ap/notes/{id}", get(notes::note))
        .route("/ap/notes/{id}/replies", get(notes::replies))
        .route("/ap/users/{slug}/inbox", post(inbox::user_inbox))
        .route("/ap/inbox", post(inbox::shared_inbox))
        // OpenWebAuth (routes/openwebauth.js): token-endpoint, aanmelden en
        // toestemming vóór `?owt=`/`?zid=` en de CSRF-poort.
        .route("/owa/token", any(owa::token))
        .route("/owa/login", post(owa::login))
        .route("/magic", get(owa::magic_page).post(owa::magic_post))
        .route("/owa/logout", get(owa::logout))
        .merge(rest)
        .layer(from_fn_with_state(state.clone(), guard::fall_through))
        .layer(from_fn_with_state(state.clone(), actor::users_gate))
        .layer(from_fn_with_state(state.clone(), routes::ap_gate))
        .layer(from_fn_with_state(state.clone(), session::layer))
        .layer(from_fn_with_state(state.clone(), security_headers))
        .with_state(state.clone());
    // Om de hele router heen, niet per route: zie routes::express_methods.
    Router::new().fallback_service(routes).layer(from_fn_with_state(state, routes::express_methods))
}

pub type App = MapRequest<Router, fn(Request) -> Request>;

/// De hele app zoals hij geserveerd wordt: het pad eerst genormaliseerd, zoals
/// Express het zou matchen, en dan pas de router.
pub fn app(state: AppState) -> App {
    MapRequestLayer::new(normalize_path as fn(Request) -> Request).layer(router(state))
}
