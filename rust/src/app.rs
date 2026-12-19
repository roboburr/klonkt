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
use crate::routes::{
    self, account, actor, admin, admin_audio, admin_extras, admin_listeners, admin_media, admin_migrate, admin_paid,
    admin_patreon, admin_playlists, admin_seo, admin_settings, admin_sites, admin_stats, admin_updates, admin_users, ap_extra,
    audio, auth, c2s, fedi, guard, hub, inbox, messages, music, news, nodeinfo, notes, oauth, outbox, owa, pages, paid, pap_actor, pap_admin,
    pap_departure, posts, push, reset, signup, webfinger,
};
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
    /// Rate limiter voor `POST /account/delete` (`accountDeletionLimiter`, 5/15m).
    pub account_deletion_limiter: Arc<RateLimiter>,
    /// Actieve archiefdownloads per site-slug (`MemberDownload.js`).
    pub export_running: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    /// Lopende accountverwijderingen per user-id (`PapDeparture.js`).
    pub departure_busy: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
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
            account_deletion_limiter: Arc::new(RateLimiter::account_deletion()),
            export_running: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
            departure_busy: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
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
    let pap = state.cfg.pap;
    let mut rest = Router::new()
        // Inloggen en accounts (routes/auth.js), voor zover het zonder pagina kan.
        .route("/auth/login", get(auth::login_page).post(auth::login))
        .route("/auth/admin", get(auth::admin_page))
        .route("/auth/register", get(auth::register_page).post(signup::register))
        .route("/auth/enroll", get(signup::enroll_page).post(signup::enroll))
        .route("/auth/reset-request", get(auth::reset_request_page).post(reset::request))
        .route("/auth/reset/{token}", get(reset::page).post(reset::apply))
        .route("/auth/logout", get(auth::logout).post(auth::logout))
        // Accountbeheer (routes/account.js).
        .route("/account", get(account::page))
        .route("/account/profile", post(account::profile))
        .route("/account/lang", post(account::lang))
        .route("/account/site", post(account::site))
        .route("/account/links", post(account::links))
        .route("/account/oauth/revoke", post(account::oauth_revoke))
        .route("/account/password", post(account::password))
        .route("/account/avatar", post(account::avatar).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/account/avatar/remove", post(account::avatar_remove));
    if pap {
        rest = rest
            .route("/account/follow-requests", post(account::follow_requests))
            .route("/account/sent-follow-requests/retract", post(account::sent_follow_retract))
            .route("/account/actor/settings", post(pap_actor::settings))
            .route("/account/actor/move", post(pap_actor::move_post))
            .route("/account/actor/following.csv", get(pap_actor::following_csv_get))
            .route("/account/actor/following", post(pap_actor::following_import))
            .route("/account/delete", get(pap_departure::delete_page).post(pap_departure::delete_post))
            .route("/account/delete/ask", post(pap_departure::delete_ask))
            .route("/account/delete/cancel", post(pap_departure::delete_cancel))
            .route("/account/delete/move", post(pap_departure::delete_move))
            .route("/account/delete/now", post(pap_departure::delete_now))
            .route("/account/download/{what}", get(pap_departure::download))
            .route("/admin", get(pap_admin::root))
            .route("/admin/activity", get(pap_admin::activity))
            .route("/admin/accounts", get(pap_admin::accounts_open).post(pap_admin::accounts_create))
            .route("/admin/users", get(pap_admin::accounts_open))
            .route("/admin/accounts/{id}/review", post(pap_admin::account_review))
            .route("/admin/users/{id}/moderator", post(pap_admin::user_moderator))
            .route("/admin/users/{id}/suspension", post(pap_admin::user_suspension))
            .route("/admin/reports", get(pap_admin::reports))
            .route("/admin/reports/{id}/review", post(pap_admin::report_review))
            .route("/admin/reports/{id}/posts/{post_id}", post(pap_admin::report_post_action))
            .route("/admin/audit", get(pap_admin::audit))
            .route("/admin/storage", get(pap_admin::storage))
            .route("/admin/storage/thumbnails/clear", post(pap_admin::storage_clear))
            .route("/admin/community", get(pap_admin::community_get).post(pap_admin::community_post).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/admin/stats", get(pap_admin::stats))
            .route("/admin/updates", get(pap_admin::updates))
            .route("/admin/manual", get(pap_admin::manual));
    } else {
        if state.cfg.audio {
            rest = rest
                .route("/admin/audio", get(admin_audio::list))
                .route("/admin/audio/upload", post(admin_audio::upload).layer(axum::extract::DefaultBodyLimit::disable()))
                .route("/admin/audio/cleanup", get(admin_audio::cleanup_get).post(admin_audio::cleanup_post))
                .route("/admin/audio/create-link", post(admin_audio::create_link))
                .route("/admin/audio/api/albums", get(admin_audio::api_albums))
                .route("/admin/audio/api/{id}", get(admin_audio::api_get).post(admin_audio::api_update))
                .route("/admin/audio/api/{id}/cover", post(admin_audio::api_cover).layer(axum::extract::DefaultBodyLimit::disable()))
                .route("/admin/audio/api/{id}/replace-audio", post(admin_audio::api_replace_audio).layer(axum::extract::DefaultBodyLimit::disable()))
                .route("/admin/audio/{id}/downloadable", post(admin_audio::toggle_downloadable))
                .route("/admin/audio/{id}/fedi-open", post(admin_audio::fedi_open))
                .route("/admin/audio/{id}/delete", post(admin_audio::delete_track))
                .route("/admin/playlists", get(admin_playlists::page))
                .route("/admin/playlists/api/list", get(admin_playlists::api_list))
                .route("/admin/playlists/api/tracks", get(admin_playlists::api_tracks))
                .route("/admin/playlists/api", post(admin_playlists::api_create))
                .route("/admin/playlists/api/{id}", get(admin_playlists::api_get).post(admin_playlists::api_update))
                .route("/admin/playlists/api/{id}/delete", post(admin_playlists::api_delete))
                .route("/admin/playlists/api/{id}/cover", post(admin_playlists::api_cover).layer(axum::extract::DefaultBodyLimit::disable()))
                .route("/admin/listeners", get(admin_listeners::list))
                .route("/audio/stream/{filename}", get(audio::stream))
                .route("/audio/track/{id}/post", get(audio::track_post));
        }
        rest = rest
            .route("/admin", get(admin::index))
            .route("/admin/handleiding", get(admin::handleiding))
            .route("/admin/media", get(admin_media::images))
            .route("/admin/media/videos", get(admin_media::videos))
            .route("/admin/media/videos/delete", post(admin_media::delete_video))
            .route("/admin/media/delete", post(admin_media::delete_image))
            .route("/admin/media/cleanup", post(admin_media::cleanup))
            .route("/admin/migrate", get(admin_migrate::page))
            .route("/admin/migrate/pull", post(admin_migrate::pull))
            .route("/admin/migrate/aliases", post(admin_migrate::aliases))
            .route("/admin/migrate/export", get(admin_migrate::export))
            .route("/admin/migrate/import", post(admin_migrate::import).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/admin/users", get(admin_users::list))
            .route("/admin/users/{id}/role", post(admin_users::set_role))
            .route("/admin/users/{id}/delete", post(admin_users::delete))
            .route("/admin/sites/upload-photo", post(admin_sites::upload_photo).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/admin/sites", get(admin_sites::list))
            .route("/admin/sites/new", get(admin_sites::new_form))
            .route("/admin/sites/create", post(admin_sites::create))
            .route("/admin/sites/{slug}/edit", get(admin_sites::edit_form))
            .route("/admin/sites/{slug}/save", post(admin_sites::save))
            .route("/admin/sites/{slug}/move", post(admin_sites::move_post))
            .route("/admin/sites/{slug}/make-primary", post(admin_sites::make_primary))
            .route("/admin/sites/{slug}/delete", post(admin_sites::delete))
            .route("/admin/settings", get(admin_settings::page).post(admin_settings::save).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/admin/settings/smtp", post(admin_settings::smtp))
            .route("/admin/settings/footer", post(admin_settings::footer))
            .route("/admin/settings/ap", post(admin_settings::ap_mode))
            .route("/admin/settings/smtp/test", post(admin_settings::smtp_test))
            .route("/admin/seo", get(admin_seo::form).post(admin_seo::save))
            .route("/admin/seo/api/musicbrainz", get(admin_seo::mb_search))
            .route("/admin/seo/api/musicbrainz/terugweg", get(admin_seo::mb_backlink))
            .route("/admin/stats", get(admin_stats::page))
            .route("/admin/stats/exclude-ip", post(admin_stats::exclude_ip))
            .route("/admin/updates", get(admin_updates::page))
            .route("/admin/updates/run", post(admin_updates::run_post))
            .route("/admin/patreon/connect", get(admin_patreon::connect))
            .route("/admin/patreon/callback", get(admin_patreon::callback))
            .route("/admin/patreon/disconnect", get(admin_patreon::disconnect))
            .route("/admin/paid", get(admin_paid::page).post(admin_paid::save))
            .route("/admin/paid/disconnect", post(admin_paid::disconnect))
            .route("/admin/epk", get(admin_extras::epk_get).post(admin_extras::epk_post))
            .route("/admin/newsletter", get(admin_extras::newsletter_get))
            .route("/admin/newsletter/send", post(admin_extras::newsletter_send))
            .route("/admin/shows", get(admin_extras::shows_get).post(admin_extras::shows_post))
            .route("/admin/shows/toggle", post(admin_extras::shows_toggle))
            .route("/admin/shows/{id}/delete", post(admin_extras::shows_delete))
            .route("/admin/push", get(admin_extras::push_page))
            .route("/paid/link", get(paid::link))
            .route("/paid/callback", get(paid::callback))
            .route("/paid/register", post(paid::register))
            .route("/paid/challenge", get(paid::challenge))
            .route("/paid/unlock", post(paid::unlock))
            .route("/posts/upload-image", post(posts::upload_image).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/posts/upload-reply-media", post(posts::upload_reply_media).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/posts/new", get(posts::new_form))
            .route("/posts/create", post(posts::create))
            .route("/posts/{slug}/edit", get(posts::edit_form))
            .route("/posts/{slug}/save", post(posts::save))
            .route("/posts/{slug}/delete", post(posts::delete))
            .route("/posts/{slug}/fedi-reply", post(fedi::post_fedi_reply))
            .route("/posts/{slug}/fedi-react", post(fedi::post_fedi_react))
            .route("/authorize_interaction", get(fedi::interact_get).post(fedi::interact_post))
            .route("/authorize_interaction/vote", post(fedi::interact_vote))
            .route("/authorize_interaction/report", post(fedi::interact_report))
            .route("/authorize_interaction/like", post(fedi::interact_like))
            .route("/authorize_interaction/boost", post(fedi::interact_boost))
            .route("/authorize_interaction/follow", post(fedi::interact_follow))
            .route("/fediverse", get(fedi::redirect_messages))
            .route("/notifications", get(fedi::redirect_messages))
            .route("/following", get(fedi::redirect_connect))
            .route("/followers", get(fedi::redirect_connect))
            .route("/connect", get(news::connect_page))
            .route("/news", get(news::news_page))
            .route("/news/follow", post(news::news_follow))
            .route("/news/unfollow", post(news::news_unfollow))
            .route("/news/autoboost", post(news::news_autoboost))
            .route("/news/like", post(news::news_like))
            .route("/news/boost", post(news::news_boost))
            .route("/news/vote", post(news::news_vote))
            .route("/news/following.csv", get(news::following_csv_get))
            .route("/news/following/import", post(news::following_import).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/news/media", get(news::news_media))
            .route("/news/preview", get(messages::preview_page))
            .route("/news/preview/revisions", get(messages::preview_revisions))
            .route("/hub", get(hub::hub_page))
            .route("/hub/audio", get(hub::hub_audio))
            .route("/hub/recent", get(hub::hub_recent))
            .route("/hub/played", post(hub::hub_played))
            .route("/messages", get(messages::messages_page))
            .route("/messages/read", post(messages::messages_read))
            .route("/messages/guardianship", post(messages::messages_guardianship))
            .route("/messages/quick-reply", post(messages::messages_quick_reply))
            .route("/messages/reply", post(messages::messages_reply))
            .route("/fediverse/{id}/delete", post(fedi::fediverse_delete))
            .route("/fediverse/{id}/edit", post(fedi::fediverse_edit))
            .route("/interactions/{id}/remove", post(fedi::interaction_remove))
            .route("/interactions/{id}/report", post(fedi::interaction_report))
            .route("/followers/{id}/remove", post(fedi::follower_remove))
            .route("/connect/approve-followers", post(fedi::connect_approve_followers))
            .route("/connect/add-to-hub", post(fedi::connect_add_to_hub))
            .route("/hub/status", get(fedi::hub_status))
            .route("/hub/join", post(fedi::hub_join))
            .route("/hub/leave", post(fedi::hub_leave))
            .route("/sent-follow-requests/retract", post(fedi::sent_follow_retract))
            .route("/follow-requests/{decision}", post(fedi::follow_request_decide))
            .route("/blocking", get(fedi::blocking_page))
            .route("/blocking/add", post(fedi::blocking_add))
            .route("/blocking/remove", post(fedi::blocking_remove))
            .route("/boosts", get(fedi::boosts_page))
            .route("/boosts/undo", post(fedi::boosts_undo))
            .route("/push/vapid", get(push::vapid))
            .route("/push/subscribe", post(push::subscribe))
            .route("/push/unsubscribe", post(push::unsubscribe))
            .route("/push/alerts", post(push::alerts))
            .route("/push/test", post(push::test_ping));
    }
    let rest = rest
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
        .route("/ap/users/{slug}/outbox", get(outbox::outbox).post(c2s::outbox_post))
        .route("/ap/users/{slug}/featured", get(notes::featured))
        .route("/ap/users/{slug}/follow", get(ap_extra::follow_page))
        .route("/ap/users/{slug}/follow-qr.png", get(ap_extra::follow_qr))
        .route("/ap/users/{slug}/door", get(ap_extra::door_get).put(c2s::door_put).delete(c2s::door_delete))
        .route("/ap/users/{slug}/openDoors", get(c2s::open_doors_get).put(c2s::open_doors_put))
        .route("/ap/users/{slug}/migration", get(ap_extra::migration))
        .route("/ap/users/{slug}/moves", get(ap_extra::moves))
        .route("/ap/users/{slug}/conversations", get(c2s::conversations))
        .route("/ap/users/{slug}/messages", get(c2s::messages))
        .route("/ap/users/{slug}/liked", get(c2s::liked))
        .route("/ap/users/{slug}/blocked", get(c2s::blocked))
        .route("/ap/users/{slug}/follow-requests", get(c2s::follow_requests))
        .route("/ap/users/{slug}/sent-follow-requests", get(c2s::sent_follow_requests))
        .route("/ap/users/{slug}/queues/offers", get(c2s::queue_offers))
        .route("/ap/users/{slug}/queues/follows", get(c2s::queue_follows))
        .route("/ap/users/{slug}/queues/outgoing-follows", get(c2s::queue_outgoing_follows))
        .route("/ap/users/{slug}/queues/wards", get(c2s::queue_wards))
        .route("/ap/users/{slug}/queues/guardians", get(c2s::queue_guardians))
        .route("/ap/users/{slug}/queues/help", get(c2s::queue_help))
        .route("/ap/users/{slug}/log", get(c2s::log_get))
        .route("/ap/users/{slug}/card", get(c2s::card))
        .route("/ap/users/{slug}/thread", get(c2s::thread))
        .route("/ap/users/{slug}/object", get(c2s::object))
        .route("/ap/users/{slug}/chain", get(c2s::chain))
        .route("/ap/users/{slug}/actors/refresh", post(c2s::actors_refresh))
        .route("/ap/users/{slug}/identityProofs", post(c2s::identity_proofs_post).delete(c2s::identity_proofs_delete))
        .route(
            "/ap/users/{slug}/uploadMedia",
            post(c2s::upload_media).layer(axum::extract::DefaultBodyLimit::disable()),
        )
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
        .route("/ap/users/{slug}/inbox", get(c2s::inbox_get).post(inbox::user_inbox))
        .route("/ap/inbox", post(inbox::shared_inbox))
        // OAuth 2.0 (routes/oauth.js).
        .route("/.well-known/oauth-authorization-server", get(oauth::metadata))
        .route("/oauth/register", post(oauth::register))
        .route("/oauth/authorize", get(oauth::authorize_get).post(oauth::authorize_post))
        .route("/oauth/token", post(oauth::token))
        // OpenWebAuth (routes/openwebauth.js): token-endpoint, aanmelden en
        // toestemming vóór `?owt=`/`?zid=` en de CSRF-poort.
        .route("/owa/token", any(owa::token))
        .route("/owa/login", post(owa::login))
        .route("/magic", get(owa::magic_page).post(owa::magic_post))
        .route("/owa/logout", get(owa::logout))
        .route("/ws/views", get(crate::live::ws_views))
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
