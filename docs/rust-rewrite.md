# Klonkt in Rust

> **Onaf: niet uitrollen.** Node (`npm start`) blijft de server tot de
> big bang. Klaar zijn de stappen 1 tot en met 5 (transport, HTTP-signatures,
> key-cache, ondertekend AP-lezen, OpenWebAuth, uitgaande bezorging met backoff,
> de binnenkomende S2S-inbox, uitgaande publicaties, reacties, blokkades,
> follow/door/migration/moves, OAuth 2.0 en alle C2S-endpoints) en van stap 6
> ronde 1 (thumbnails, LiveSocket `/ws/views` en het Guardian PWA) en ronde 2
> (`/account/*`, `/account/actor/*`, `/account/delete*`, `/account/download/*`
> en PAP `/admin/*`) en ronde 3 (beheerpaneel, gebruikers/sites, instellingen,
> SEO/MusicBrainz, statistiek, updates, Patreon/paid, EPK/nieuwsbrief/shows en
> `/push/*`); de rest van stap 6 (media/migrate/audio/playlists/listeners,
> post-CRUD en Krant/Connect/Messages), achtergrondwerk (7) en het schema (8)
> nog niet. Zie "Stand" en "Volgorde van de volgende stappen". Uitrollen alleen met uitdrukkelijke
> toestemming van Robin. Wie het werk overneemt:
> [rust-rewrite-handover.md](rust-rewrite-handover.md).

De Node-server (Express, EJS, better-sqlite3) wordt herschreven in Rust. Dit
document legt vast hoe, waarom zo, en hoe ver het is. Het werk staat op de
branch `wip/rust-rewrite`, in de map `rust/`.

## Het besluit (Robin, 9-12-2026)

| Vraag | Keuze | Waarom |
|---|---|---|
| Strategie | **Big-bang** | Rust groeit naast Node tot het alles kan, en vervangt Node dan in één keer. |
| Webframework | **axum 0.8** (tokio, tower) | De gangbare keuze; middleware als tower-lagen, goede WebSocket-ondersteuning voor LiveSocket later. |
| SQLite | **rusqlite** (gebundelde SQLite) met een r2d2-pool | Synchroon zoals better-sqlite3, dus de SQL uit de Node-code gaat bijna letterlijk mee. |
| Templates | **minijinja** | Jinja-syntax, runtime geladen: een template aanpassen vraagt geen rebuild, net als nu met EJS. |
| Eerste route | **WebFinger, host-meta en NodeInfo** | Lezen, JSON, door elke Mastodon-lookup gebruikt, met bestaande Node-toetsen om tegen te bewijzen. |

Overwogen en niet gekozen: Rust vooraan als proxy die route voor route
overneemt (stapsgewijs, de rest doorgestuurd naar Node), en hetzelfde via
Caddy per pad. Die hadden elke route meteen live gezet. Met big-bang draait er
niets van Rust in productie tot het eind, en dus moet gelijkwaardigheid
expliciet bewezen worden in plaats van door gebruik. Daarvoor is
`rust/tools/parity.mjs` (zie onder).

**Uitrollen:** niets van deze branch gaat naar klonkt-dev, soundfabrics of een
andere instance zonder uitdrukkelijke toestemming.

## Wat "klaar" betekent voor de big bang

De Rust-binary kan in de plaats van `node src/server.js` op een bestaande
installatie, zonder dat iemand iets merkt:

1. **Dezelfde database, zonder conversie.** Hij opent `DATABASE_PATH` met
   dezelfde pragma's (WAL, foreign keys, busy_timeout 5000, synchronous
   NORMAL).
2. **Dezelfde URL's met hetzelfde antwoord**: status, headers en body, ook wat
   Express er stilletjes bijdeed (charset, zwakke ETag, 304, helmet-headers,
   rate-limit-headers).
3. **Dezelfde sessies.** Wie ingelogd is, blijft ingelogd: dezelfde cookie
   (`pcms.sid`, ondertekend met `SESSION_SECRET` of `.session-secret`) en
   dezelfde `sessions`-tabel.
4. **Hetzelfde achtergrondwerk**: scheduler, bezorging met backoff,
   door-watch, wake-watch, de LiveSocket.
5. **Het schema is van Rust**: de migraties uit `src/config/database.js` zijn
   overgezet en Rust maakt een lege database zelf aan.

## Spelregels voor elke overgezette route

- **Zelfde database, schema van Node tot stap 8.** Tot het schema is
  overgezet, maakt en migreert Rust geen tabellen. Hij weigert te starten op
  een database zonder Klonkt-schema. De toetsen laden het schema dat Node
  aanmaakt: `rust/tests/fixtures/schema.sql`, gegenereerd door
  `rust/tools/dump-schema.mjs`. Na een Node-migratie draai je dat script
  opnieuw, en de diff laat zien wat er veranderde.
- **Gemeten, niet aangenomen.** Elke route krijgt gevallen in
  `rust/tools/parity.mjs`, dat de echte Node-server en de Rust-server naast
  elkaar start op dezelfde database en per verzoek status, alle headers en de
  body vergelijkt.
- **De Node-toetsen gaan mee.** Wat `test/*.test.js` voor een route vastlegt,
  komt in `rust/tests/*.rs`, plus wat Node impliciet deed.
- **Zelfde vorm.** Een route is een synchrone functie op een `&Connection` die
  een `Reply` teruggeeft (`status`, `set`, `send`, `end`, zoals Express); de
  async-handler eromheen draait hem via `Db::run`. De SQL gaat letterlijk mee.
- **Huisregels uit CLAUDE.md**: commentaar en commitberichten in het
  Nederlands, identifiers in het Engels, URL-paden ongewijzigd.

## Indeling van `rust/`

```
Cargo.toml, Cargo.lock
src/main.rs                   starten: .env, instellingen, database, luisteren
src/lib.rs                    de publieke API van de workspace
src/app.rs                    de router, in de volgorde van server.js
core/src/app.rs               de gedeelde applicatiestatus (AppState)
config/src/config.rs                 omgevingsvariabelen met de standaarden van Node
storage/src/db.rs                     pool, pragma's, schemacontrole, Db::run
http/src/lib.rs               padnormalisatie (//pad, slash aan het eind)
http/src/reply.rs             res.send / res.end met charset, ETag en 304
http/src/request.rs           baseUrl, hostOf, asciiHost, req.ip en de rate-limit-sleutel
core/src/http/security.rs          helmet-headers, CSP met nonce, Permissions-Policy
http/src/rate_limit.rs        express-rate-limit (geheugen, venster per sleutel, draft-6-headers)
http/src/body.rs              req.body en req.query: bodyParser (JSON, formulier) en qs
http/src/negotiate.rs         req.accepts (accepts + negotiator), voor res.redirect en res.format
foundation/src/js.rs                     JS-gedrag dat ertoe doet: encodeURIComponent, decodeURIComponent,
                              encodeurl, trim, Number(), new Date().toISOString(),
                              JSON.stringify (met de sleutelvolgorde van JS), JCS
storage/src/row.rs                    een databaserij zoals JavaScript hem zag (`site.title || site.slug`)
identity/src/identity_proof.rs         FEP-c390: did:key, eddsa-jcs-2022, de verklaring
storage/src/sites.rs                  hoofdsite, openbare site, apEnabled, PAP-zichtbaarheid, vertrek (`pap_closing_at`, `pap_departed`) en schorsing
core/src/oauth.rs                  bearertokens: inspectBearer, verifyBearer, needFor, scopes, FEP-c180
core/src/session.rs                express-session met de SqliteSessionStore: de ondertekende cookie, de
                              tabel `sessions`, bewaren, aanraken, regenereren; SESSION_SECRET
identity/src/password.rs               bcrypt zoals bcryptjs (`$2a$`, kost 10), DUMMY_HASH
foundation/src/random.rs                 crypto.randomBytes en randomUUID
storage/src/settings.rs               app_settings lezen en schrijven (getSetting, setSetting)
core/src/i18n.rs                   resolveLang (welke taal een bezoeker krijgt) en t(): de teksten uit
                              locales/i18n.json, met {naam} ingevuld zoals i18n.js
core/src/view.rs                   de templates: minijinja met de regels van EJS (escapen, String(),
                              waarheid), en de filters en functies die de views gebruiken
core/src/render.rs                 renderPage uit middleware/render.js: htmx-fragment met de chrome
                              out-of-band, of de hele pagina in de shell; de nonce in elk <script>
content/src/shell.rs                  wat shell.ejs bovenaan uitrekende: titel, robots, canonical,
                              og- en twitterkaart, JSON-LD, feeds, palet, lay-out
core/src/mail.rs                   config/mailer.js: SMTP uit Beheer of de omgeving, zoals nodemailer
presentation/src/themes.rs                 de lay-outpakketten (src/themes), voor shaer:theme op de actor
foundation/src/dates.rs                  datums zoals de views ze schreven: toLocaleDateString en toLocaleString
                              (nl-NL, ICU), formatDate en formatDateTime
presentation/src/platforms.rs              de platformen van de profiellinks (PlatformIcons.js), uit data/platforms.json
social/src/inbox.rs                  de bel van een beheerder: getNotifications, de tellers, getBellNotifications
core/src/access.rs                 wie een post mag lezen (PostAccessService) en wie er kijkt (viewerFor)
content/src/cards.rs                  wat post-card.ejs en post-tile.ejs vooraf uitrekenden: link, beeld, titel, tags
core/src/stats.rs                  de paginateller van StatsService.js: pageviews en bezoekers zonder cookies
content/src/note_render.rs            eigen emoji's (FEP-9098) in een reactie en een naam, uit NoteRender.js
presentation/src/embed.rs                  AudioEmbedService.js: spelers en embeds (YouTube, Spotify, Bandcamp ...),
                              [[track:]], [[album:]], [[playlist:]], [[link:]], het bandje
content/src/post_body.rs              het lijf van een post zoals de pagina het toont (renderPostBodyHtml,
                              bakePostContent, linkifyBody) en de teaser van een betaalde post
social/src/interactions.rs           getInteractions: de reacties uit het fediverse onder een post, likes, boosts
social/src/poll_view.rs              ownPollView en pollTally: een peiling op een eigen post, met de stand
media/src/music_meta.rs             MusicMeta.build: schema.org MusicRecording of MusicAlbum als JSON-LD
core/src/paid.rs                   betaalde posts: signBlob en verifyBlob (CryptoBox.js, scrypt-sleutel uit
                              PAID_SECRET of .paid-secret), de minimumprijs, de Patreon-link
content/src/markdown.rs               MarkdownService.render: marked 11 (gfm, breaks) op pulldown-cmark, en
                              de schoonmaak erna; voor de changelog
ap-model/src/ap/mod.rs                 ActivityPub-primitieven: context, ids, sendAP, pagedCollection, paginaNr
ap-model/src/ap/context.json           AP_CONTEXT, gegenereerd uit de Node-code
ap-model/src/ap/actor.rs               buildActor, channelUrls, sleutels, guardianship-velden, buildActorRef
ap-model/src/ap/note.rs                buildNote (post, betaalde teaser, antwoord), peilingen, Emoji Story, quotes
ap-model/src/ap/music.rs               de muziek: open tracks als Audio, het bandje, het album, de uitgaveregel,
                              en de collecties (tracks, library, playlists, de losse tracks van een post)
text/src/lib.rs                linkHashtags, linkUrls, Hashtag- en Mention-tags, tagParts, mediaType,
                              welke URL een speler is (detectProvider)
ap-model/src/ap/thread.rs              de replies onder een note, en wie een verzonden note mag lezen
ap-model/src/ap/outbox.rs              outboxSlice, buildOutbox, de byline, citaat- en linkkaart voor de eigen app
ap-transport/src/ap/key_cache.rs           per-actor sleutelcache (TTL 12u, LRU max 2000, refetch-limiet 60s)
ap-model/src/ap/signers.rs             ondertekenaarkeuze (keyFetchSigners, signerInAudience), acting_as en
                              toegangspoorten (outboxAudience, mayReadNote, mayReadSentNote)
ap-transport/src/ap/transport.rs           SSRF-poort (safe_fetch), RSA-SHA256 HTTP Signatures, verify_request en fetch_actor
federation/src/ap/delivery.rs            uitgaande bezorging (deliver, deliver_now_or_queue, enqueue_delivery,
                              cancel_undelivered, process_delivery_queue met wachtrij, backoff en
                              offline-herkenning)
src/routes/mod.rs             de ActivityPub-poort (federatie aan/uit, rate limit), de 404, fouten,
                              en Express' methoden (geen 405; OPTIONS met Allow)
federation-web/src/routes/webfinger.rs       /.well-known/webfinger, host-meta, host-meta.json
federation-web/src/routes/nodeinfo.rs        /.well-known/nodeinfo, /nodeinfo/2.1
federation-web/src/routes/actor.rs           de poort op /ap/users/:slug, de actor, followers, following
federation-web/src/routes/notes.rs           /ap/notes/:id, /ap/notes/:id/replies, /ap/users/:slug/featured
federation-web/src/routes/outbox.rs          /ap/users/:slug/outbox
federation-web/src/routes/music.rs           /ap/users/:slug/tracks[/:id], /library[/followers], /playlists[/:id],
                              /posts/:id/tracks
src/routes/pages.rs           de terugvalroute: content negotiation op de menselijke URL's, verder
                              de 404-pagina
core/src/routes/guard.rs           checkOrigin (CSRF), de kijkerpoort met de kijkerpagina en `closing_gate` voor
                              vertrekkende PAP-accounts; requireAuth, requireGod
auth-web/src/routes/auth.rs            /auth/login, /auth/logout, de doorverwijzingen van de inlogpagina's,
                              en de limiters van rate-limit.js voor een route (`behind`)
auth-web/src/routes/signup.rs          /auth/register (het eerste account), /auth/enroll (PAP)
auth-web/src/routes/reset.rs           /auth/reset-request, /auth/reset/:token
federation-web/src/routes/owa.rs             OpenWebAuth (FEP-61cf): /owa/token, POST /owa/login, /magic met
                              owaMagicLimiter (pages/owa-consent.html), /owa/logout, ?owt= en ?zid=
core/src/routes/ward_profile.rs    de wardmodus: een site met guardians laat een bezoeker alleen het profiel zien
site-web/src/routes/posts.rs           de voorpagina, het archief, gerelateerde berichten en de pagina van één bericht (routes/posts.js)
site-web/src/routes/search.rs          /search en /search/results: posts (FTS5), nummers, optredens, pagina's
site-web/src/routes/listings.rs        /tag/:tag, /type/:type, /users/:username, /changelog, /lang/:code
site-web/src/routes/circle.rs          /cirkel: de posts van uitgelichte accounts en eigen boosts
site-web/src/routes/premium.rs         de premium- en audiopagina's: /pers, /nieuwsbrief, /downloads, /download/:id,
site-web/src/routes/premium/*.rs       /links, /embed, /shows, en de inschrijvingen (SubscriberService.js)
site-web/src/routes/feeds.rs           /feed.xml, /tracks.xml, /atom.xml, /sitemap.xml (routes/feed.js)
site-web/src/routes/site_files.rs      /manifest.webmanifest, /favicon.svg en .ico, /sw.js (uit server.js)
src/routes/sw.js              de service worker, letterlijk uit server.js (een toets bewaakt dat)
static-web/src/routes/static_files.rs    /assets, /media, /themes/:id/:version/:file (express.static, send 0.19)
core/src/routes/og.rs              /og/:slug.png (1200x630 PNG via resvg en Fraunces, gedeelde cache)
http/src/mime_types.rs        de extensies van mime 1.6 (gegenereerd door tools/dump-mime-types.mjs)
tests/common/mod.rs           een Klonkt in de toetsen: echte file, Node-schema, app zonder netwerk
tests/*.rs                    per onderwerp, met de gevallen uit de Node-toetsen
tests/fixtures/schema.sql     het schema dat Node aanmaakt (gegenereerd)
tests/fixtures/embed-cases.json, post-services-cases.json, markdown-cases.json
                              wat Node teruggaf voor de embeds, de postdiensten en marked (gegenereerd)
templates/                    de views van Node als minijinja (gegenereerd, zie ejs2jinja.py)
locales/i18n.json             het woordenboek uit services/i18n.js (gegenereerd)
data/platforms.json           de platformen uit PlatformIcons.js (gegenereerd)
tools/dump-schema.mjs         genereert schema.sql
tools/dump-ap-context.mjs     genereert ap-model/src/ap/context.json
tools/dump-i18n.mjs           genereert locales/i18n.json
tools/dump-platforms.mjs      genereert data/platforms.json
tools/dump-embed-cases.mjs    genereert tests/fixtures/embed-cases.json
tools/dump-post-services.mjs  genereert tests/fixtures/post-services-cases.json
tools/dump-markdown-cases.mjs genereert tests/fixtures/markdown-cases.json (de changelogs en losse gevallen)
tools/ejs2jinja.py            genereert templates/ uit src/views, streng: wat niet vanzelf gaat,
tools/ejs2jinja/<view>.py     staat per view in een tabel; --check ziet of ze nog kloppen
tools/parity.mjs              Node en Rust naast elkaar op dezelfde database
```

## Draaien

Vanuit de wortel van de repo:

```bash
cargo test --workspace --manifest-path rust/Cargo.toml
```

```bash
cargo build --manifest-path rust/Cargo.toml && node rust/tools/parity.mjs
```

```bash
DATABASE_PATH=storage/database.sqlite PORT=3051 cargo run --manifest-path rust/Cargo.toml
```

De server leest dezelfde variabelen als Node (`DATABASE_PATH`, `PORT`, `HOST`,
`PUBLIC_BASE_URL`, `NODE_ENV`, `TRUST_PROXY`, `KLONKT_MODE`, `PAP_ENROLLMENT`,
`HSTS_STRICT`, `SESSION_SECRET`, `KLONKT_DEFAULT_LANG`, `SMTP_HOST`, `SMTP_PORT`,
`SMTP_USER`, `SMTP_PASS`, `SMTP_FROM`) en ook een `.env` in de werkmap. Zonder
`SESSION_SECRET` leest hij `.session-secret` naast de database, net als Node,
en maakt hem anders aan; zo ondertekenen beide servers met hetzelfde geheim. Eén erbij: `THEMES_DIR`, de map
met lay-outpakketten. Node vond die naast zijn broncode; de binary zoekt
standaard `src/themes` vanaf de werkmap, dus start hem vanuit de wortel van de
repo of zet `THEMES_DIR`. Naast een draaiende Node-server
op dezelfde database is veilig: WAL en de busy_timeout zijn daarvoor.

De pagina's: `KLONKT_TEMPLATES` is de map met templates (standaard `rust/templates`
van de checkout waarin gecompileerd is; zet hem bij een binary die ergens anders
draait), `KLONKT_AUDIO` en `KLONKT_PREMIUM_ENABLED` (`off` zet ze uit) zoals in
Node. De versie in de voet komt uit `git rev-parse` bij het starten, anders uit
`.klonkt-version`. In ontwikkeling leest hij een gewijzigde template meteen.

Na een wijziging in een view of in `i18n.js`, vanuit `rust/`:

```bash
python3 tools/ejs2jinja.py && node tools/dump-i18n.mjs
```

`python3 tools/ejs2jinja.py --check` faalt als een template niet meer klopt
met zijn view, of als een view een tag kreeg die de tabel nog niet kent.

Toolchain: Rust 1.85 of nieuwer (edition 2024). De lockfile is opgelost voor die
`rust-version`. `scheduled-thread-pool` (van r2d2) staat vast op 0.2.7, omdat
0.2.8 parking_lot 0.13 trekt en dat rustc 1.95 wil. Na een `cargo update`:

```bash
CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo update --manifest-path rust/Cargo.toml
```

## Stand

### Stap 1: fundament en ontdekken (klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /.well-known/webfinger` (acct:, wortel, did:key) | `routes/activitypub.js` | `routes/webfinger.rs` | `tests/webfinger.rs`, uit `webfinger-bare-host`, `webfinger-hostmeta`, `webfinger-did` |
| `GET /.well-known/host-meta`, `host-meta.json` | `routes/activitypub.js` | `routes/webfinger.rs` | `tests/webfinger.rs` |
| `GET /.well-known/nodeinfo`, `/nodeinfo/2.1` | `routes/activitypub.js` | `routes/nodeinfo.rs` | `tests/nodeinfo.rs` |

Met de infrastructuur die elke volgende route nodig heeft: instellingen,
database, beveiligingsheaders met CSP-nonce, rate limit, Express-antwoorden met
ETag en 304, padnormalisatie, Express' methoden (geen 405, OPTIONS met Allow),
de federatiepoort, en identiteitsbewijzen
(getoetst tegen de W3C-testvectoren van vc-di-eddsa B.3).

`parity.mjs` bij het afronden van stap 1: 111 van de 111 verzoeken gelijk, in
vier profielen (ontwikkeling, productie achter een proxy, PAP, federatie uit).

### Stap 2, deel 1: de actor en zijn volgers (klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| alles onder `/ap/users/:slug`: bearer, scope (FEP-c180), PAP-schorsing | `routes/activitypub.js` | `routes/actor.rs` | `tests/actor.rs`, uit `scopes` |
| `GET /ap/users/:slug`: actor, of 302 naar het profiel voor een browser | `routes/activitypub.js`, `buildActor` | `routes/actor.rs`, `ap/actor.rs` | `tests/actor.rs`, uit `channel-actor`, `guardianship`, `identity-proofs` |
| `GET /ap/users/:slug/followers`, `/following`: publiek een aantal, de eigenaar de lijst (FEP-9876 verrijkt op verzoek) | `routes/activitypub.js` | `routes/actor.rs` | `tests/actor.rs` |

`parity.mjs` na deel 1: 266 van de 266 verzoeken gelijk. Het script meldt een
verschil in een JSON-body nu per pad in plaats van de hele body te tonen.

Meegekomen infrastructuur: OAuth-bearertokens (`oauth.rs`), `res.redirect` en
`req.accepts` zoals Express ze doet, `pagedCollection`, de JSON-LD-context
(gegenereerd), RSA-sleutels die bij de eerste vraag ontstaan (`rsa`-crate,
SPKI en PKCS#8 in PEM zoals Node), en de SQL-functie `pap_local_actor_slug` op
elke verbinding.

### Stap 2, deel 2, ronde 1: de berichten (klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /ap/notes/:id`: een post of een verzonden antwoord, 302 voor een browser; een DM of friends-only antwoord alleen voor de schrijver (bearer) | `routes/activitypub.js`, `buildNote`, `getOutboxNote` | `routes/notes.rs`, `ap/note.rs`, `ap/music.rs` | `tests/notes.rs` |
| `GET /ap/notes/:id/replies`: alleen de directe antwoorden | `getReplyUris` | `routes/notes.rs`, `ap/thread.rs` | `tests/notes.rs` |
| `GET /ap/users/:slug/featured`: de vastgezette posts | `buildFeatured` | `routes/notes.rs` | `tests/notes.rs` |

`buildNote` staat er helemaal: titel in de inhoud, hashtags en kale URL's als
links, het tagveld erachter, afbeeldingen en C2S-media als bijlage, audio als
link naar de speler of als Audio als hij open staat, het bandje (Mixtape) met
zijn nummers en hun album, de teaser van een betaalde post, de peiling als
Question met de stand, quotes (FEP-044f), Emoji Stories, de guardianship-hint
en wie er vermeld wordt.

`parity.mjs` na ronde 1: 463 van de 463 verzoeken gelijk. Er staan nu ruim
twintig posts, elf verzonden antwoorden en zeven binnengekomen reacties in,
elk pad door `buildNote` ergens gevuld en ergens kapot.

### Stap 2, deel 2, ronde 2: de outbox (klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /ap/users/:slug/outbox`: posts en open tracks (Create(Audio)) door elkaar op datum, gepagineerd in SQL; de eigen app (bearer) krijgt ook de fans-only posts, met byline, citaat- en linkkaart | `routes/activitypub.js`, `outboxSlice`, `buildOutbox`, `quoteObject`, `previewObject` | `routes/outbox.rs`, `ap/outbox.rs` | `tests/outbox.rs` |

De linkkaart volgt de poort van de guardians: voor een ward alleen als
`external_embeds` open staat, en de speler alleen met `external_playback`.

`parity.mjs` na ronde 2: 536 van de 536 verzoeken gelijk, met citaat- en linkkaarten in
elke vorm die Node aankan, een post van voor 2000 en een track zonder datum.

### Stap 2, deel 2, ronde 3: muziek en mensen-URL's (klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /ap/users/:slug/tracks`: alle open tracks; de eigen app (bearer) ook de gesloten | `buildTrackCollection`, `siteOpenTracks`, `magAlles` | `routes/music.rs`, `ap/music.rs` | `tests/music.rs`, uit `ap-tracks`, `ap-fw-track` |
| `GET /ap/users/:slug/tracks/:id`: één open track met eigen `@context`; een gesloten is een 404 | `openTrack`, `buildTrackAudio` | idem | idem |
| `GET /ap/users/:slug/library`, `/library/followers`: de site als Funkwhale-Library, en een lege volgerslijst | `buildLibrary` | idem | `tests/music.rs`, uit `ap-library` |
| `GET /ap/users/:slug/playlists`: kaal de URI's, verrijkt (FEP-9876) stubs met de open telling | `listPlaylistsAP` | idem | `tests/music.rs`, uit `ap-playlist-discovery` |
| `GET /ap/users/:slug/playlists/:id`: een playlist met zijn open nummers, als album of bandje, met wat de uitgavepost uitleent | `buildPlaylistCollection`, `leenVanPost` | idem | `tests/music.rs`, uit `ap-playlist`, `music-uitgave` |
| `GET /ap/users/:slug/posts/:id/tracks`: de losse tracks van een post als één uitgave | `buildPostTrackCollection` | idem | `tests/music.rs`, uit `music-uitgave` |
| content negotiation: een AP-verzoek op `/` gaat naar de actor, op `/<slug>` van een post naar zijn Note | `server.js` | `routes/pages.rs` | `tests/music.rs` |

Daarmee is ActivityPub-lezen af, op de ondertekende varianten na (stap 5).
Wat de content negotiation niet doorstuurt (een onbekende slug, een fans-only
post, `HEAD`, een pad met een `/` erin) krijgt in Node de pagina; Rust geeft
daar tot stap 4 de 404.

`parity.mjs` na ronde 3: 756 van de 756 verzoeken gelijk, en 24 bewust anders
(zie "In Rust gerepareerd, in Node nog niet"). De seed heeft er een gesloten
track met bestand, een gewone playlist, een onbekende soort, een id met een
spatie, een post met losse tracks en twee fans-only uitgaven bij gekregen. De
servers draaien nu met `TZ=UTC`.

### Stap 3, ronde 1: sessies en inloggen (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| de sessie: cookie `pcms.sid` (PAP `pap.sid`), HMAC-SHA256 over SESSION_SECRET, de tabel `sessions`; bewaren, aanraken, de Secure-cookie alleen over https | `server.js`, express-session 1.19, `SqliteSessionStore` | `session.rs` | `tests/auth.rs`, unit-toetsen in `session.rs` |
| PAP: een geschorst account valt bij het volgende verzoek uit zijn sessie | `server.js`, `papAccountSuspended` | `session.rs` | `tests/auth.rs` |
| `checkOrigin`: een wijzigend verzoek met een vreemde Origin is een 403 | `server.js` | `routes/guard.rs` | `tests/auth.rs` |
| de kijkerpoort: een kijker (of `readonly`) wijzigt niets | `server.js`, `isViewer` | `routes/guard.rs` | `tests/auth.rs` |
| `POST /auth/login`: wachtwoord tegen bcrypt, de gebruiker in de sessie, `loginLimiter`; in PAP eerst een nieuwe sessie | `routes/auth.js`, `middleware/rate-limit.js` | `routes/auth.rs` | `tests/auth.rs` |
| `GET`, `POST /auth/logout` | `routes/auth.js` | idem | idem |
| `GET /auth/login`, `/admin`, `/register`, `/reset-request`: wie ingelogd is gaat door, een verse installatie naar het eerste account | `routes/auth.js`, `safeNext` | idem | idem |

De poorten draaien waar Node ze tegenkwam: in de terugvalroute, op de /auth-
routes, en bij een verkeerde methode op een bestaand pad (`guard::fall_through`:
in Express viel zo'n verzoek door naar de rest van de app). Een `DELETE` op
`/ap/users/kid` met een vreemde Origin is dus in beide een 403, met de
rate-limitheaders van de federatie erop.

Wat een pagina toont, komt met de shell in stap 4: het formulier, de melding
bij een mislukte inlog, de kijkerpagina. Tot dan geeft Rust daar de 404 (voor
een GET), of de juiste status en headers met alleen de melding als body.

`parity.mjs` logt nu ook in: elke server maakt bij `POST /auth/login` zijn eigen
sessie, en de cookie van Node gaat daarna naar beide servers, net als die van
Rust. Zo is bewezen dat Rust de sessies van Node leest en Node die van Rust:
bij de overstap blijft iedereen ingelogd. Een geval met `pagina` telt als
gelijk als Node 200 geeft en Rust 404 (de pagina van stap 4); `koppen`
vergelijkt alleen de status en de genoemde headers. Een Set-Cookie wordt
vergeleken zonder de sid en de handtekening, en met de vervaldatum binnen vijf
seconden. Stand na ronde 1: 897 van de 897 verzoeken gelijk (waarvan 19 een
pagina van stap 4), en 24 bewust anders, dezelfde als na stap 2.

### Stap 3, ronde 2: accounts, de resetlink en OpenWebAuth (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| `POST /auth/register`: het eerste account, de beheerder, met een eigen site in de taal van de bezoeker; daarna dicht | `routes/auth.js`, `resolveLang`, `setSetting` | `routes/signup.rs` | `tests/accounts.rs` |
| `GET`, `POST /auth/enroll`: in PAP een wachtend account met een site en een logregel, in een nieuwe sessie; een OAuth-verzoek met `expected_actor` gaat naar het inlogformulier | `routes/auth.js`, `PapAccounts.js`, `PapAudit.js` | `routes/signup.rs` | `tests/accounts.rs` |
| de `registerLimiter`: vijf pogingen per uur per IP, samen voor register, enroll en de resetlink | `middleware/rate-limit.js` | `routes/auth.rs` (`behind`) | `tests/accounts.rs`, `tests/reset.rs` |
| `POST /auth/reset-request`: een resetlink van dertig minuten, als SHA-256 in de database; per mail, in ontwikkeling zonder SMTP op de pagina | `routes/auth.js`, `config/mailer.js` | `routes/reset.rs`, `mail.rs` | `tests/reset.rs`, met een nep-SMTP-server |
| `GET`, `POST /auth/reset/:token`: het nieuwe wachtwoord, en de link is op | `routes/auth.js` | `routes/reset.rs` | `tests/reset.rs` |
| `?owt=` op elke GET na de federatie: de token eenmalig inwisselen voor `session.owa`, en uit de URL | `routes/openwebauth.js`, `OpenWebAuthService.js` | `routes/owa.rs` | `tests/owa.rs` |
| `GET /owa/logout`: weer anoniem, een lokale inlog blijft | `routes/openwebauth.js` | `routes/owa.rs` | `tests/owa.rs` |
| `requireAuth`, `requireGod`: naar het inlogformulier en terug (htmx: 401 met `HX-Redirect`) | `middleware/auth.js` | `routes/guard.rs` | unit-toetsen |

De routes staan nu in twee groepen in `app.rs`, zoals in server.js: de
federatie en `/owa/logout` eerst, dan de middleware die `?owt=` inwisselt,
dan de rest. Een GET op de actor met `?owt=` laat de token dus staan, een GET
op `/auth/login` of een pagina niet. Staat de federatie uit, dan wisselt ook
`/ap/...` in.

Mail gaat via lettre, met rustls en de CA-lijst van Mozilla (webpki-roots,
dezelfde lijst die Node meebrengt). Zoals nodemailer: poort 465 meteen TLS,
anders STARTTLS als de server het aanbiedt, één verbinding per mail, en als
EHLO-naam de hostnaam als die een punt heeft, anders `[127.0.0.1]`.

`parity.mjs` heeft vier profielen die de database veranderen: de eerste
installatie, het wachtwoord herstellen, aanmelden in PAP en OpenWebAuth. Daar
draait elke server op een eigen kopie (`apart`; de kopie komt van na het
opstarten van Node, dat bij het opstarten in de database schrijft). Na de
gevallen vergelijkt het script wat beide servers in de tabellen veranderden,
met uuid's, hashes, sid's en tijden gelijkgetrokken. De resetlink haalt het
uit de body van elke server (`haal`), en een cookie gaat naar de server die
hem gaf (`koek: 'naam:eigen'`). `PARITY_ALLEEN=OpenWebAuth` draait alleen de
profielen met die tekst in hun naam.

Stand na ronde 2: 963 van de 963 verzoeken gelijk (waarvan 25 een pagina van
stap 4, en vier keer de database na de gevallen), en 25 bewust anders: die van
ronde 1 en `?owt[]=`. 185 Rust-toetsen, npm test 1673/1673.

Wat nog niet meekomt: de pagina's (stap 4), `requireSiteManager` (wacht op
`resolveSite`, stap 4), en van OpenWebAuth `?zid=`, `POST /owa/login`,
`/owa/token` en `/owa/magic`, die een andere server ophalen (stap 5).

### Stap 4, ronde 1: de shell, de 404 en de inlogpagina's (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| `renderPage`: de pagina in `shell.ejs`, of voor htmx (`HX-Request`, `?partial=1`) alleen de pagina met de chrome out-of-band en `HX-Trigger-After-Settle`; `Vary`, `Cache-Control`, de nonce in elk `<script>` | `middleware/render.js`, `views/shell.ejs` | `render.rs`, `shell.rs`, `templates/shell.html` | `tests/pages.rs`, unit-toetsen |
| de chrome: topnav, voet, onderbalk, profiel- en verbindvel, zoekvlak, de bel van Berichten | `views/partials/*.ejs` | `templates/partials/` | parity |
| de 404-pagina, ook voor een andere methode op een bestaand pad | `server.js`, `views/pages/404.ejs` | `routes/pages.rs`, `routes/mod.rs` | `tests/pages.rs` |
| de kijkerpagina: 403, of voor htmx 200 met `HX-Retarget` | `server.js`, `views/pages/viewer-blocked.ejs` | `routes/guard.rs` | `tests/pages.rs`, `tests/auth.rs` |
| de formulieren en hun foutmeldingen: inloggen (ook `/auth/admin`), het eerste account, aanmelden in PAP, een resetlink aanvragen en gebruiken; te veel pogingen geeft htmx het formulier met de melding | `routes/auth.js`, `views/pages/auth-*.ejs`, `pap-enroll.ejs` | `routes/auth.rs`, `signup.rs`, `reset.rs` | `tests/accounts.rs`, `tests/reset.rs`, `tests/auth.rs` |
| `t()` en de taal van een pagina (sessie, gebruiker, site, `Accept-Language`) | `services/i18n.js` | `i18n.rs`, `locales/i18n.json` | unit-toetsen |

De templates zijn niet met de hand geschreven: `tools/ejs2jinja.py` zet elke
view om, en wat geen eenvoudige tag is (een naam, `t('…')`, een if of
forEach) staat met zijn Jinja in een tabel per view. Een tag die nergens
past, laat het script falen. Wat te veel JavaScript is voor een template
(het begin van `shell.ejs`, de JSON-LD) rekent `shell.rs` vooraf uit.

`parity.mjs` vergelijkt nu ook de hele pagina, op de nonce na (die is per
verzoek anders, en daarmee de ETag). Wat eerder alleen op status ging (de 404
in elk profiel, de kijker, de foutmeldingen) gaat nu helemaal. Een
gevangen resettoken staat in beide bodies als `{u1}`.

Stand na ronde 1: 975 van de 975 verzoeken gelijk, en 25 bewust anders (die
van stap 2 en 3). Bij 62 pagina's onder `/auth` zet het script de canonical,
`og:url` en de terugweg van de taalwissel van Node eerst gelijk, zie hieronder
(`≈ req.path`). 204 Rust-toetsen, npm test 1673/1673.

Wat nog niet meekomt: de bel van een sitebeheerder (`getNotifications`, de
inbox van Berichten) is leeg; een beheerder ziet in Node daar zijn meldingen.
Dat volgt in ronde 2, met de profielkop en de view-switcher (de pagina's met
een kop), home, een post en het archief, en de wardpoort. Ronde 3: de andere
openbare pagina's. Ronde 4: feeds, sitemap, manifest, favicon, `sw.js`,
`robots.txt` en de og-afbeeldingen.

### Stap 4, ronde 2: de bel, de profielkop, home, een post, het archief en de wardpoort (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| de bel van een beheerder: volgers, reacties, vermeldingen, meldingen en afgelopen eigen peilingen, de tellers, ongelezen directe berichten | `ActivityPubService.js` (`getNotifications`, `getBellNotifications`) | `inbox.rs` | `tests/site_pages.rs`, parity |
| de profielkop en de view-switcher, met de profiellinks en hun platformen | `partials/profile-header.ejs`, `view-switcher.ejs`, `PlatformIcons.js` | `templates/partials/`, `platforms.rs` | parity |
| de voorpagina: vastgepind eerst, dan per 72 als tijdlijn, leesstroom en grid; "meer laden"; zonder site de welkomstpagina; de paginateller | `routes/posts.js`, `StatsService.js`, `PostAccessService.js` | `routes/posts.rs`, `cards.rs`, `access.rs`, `stats.rs` | `tests/site_pages.rs`, parity |
| het archief, per jaar en maand in de tijdzone van de server | `routes/posts.js` | `routes/posts.rs` | `tests/site_pages.rs`, parity (ook in Europe/Amsterdam) |
| de pagina van één bericht: concept (403), direct (404), de betaalde poort en de vriendenpoort, de buren, verwante berichten, reacties uit het fediverse, de peiling, de muziek als JSON-LD, en het lijf met spelers en embeds | `routes/posts.js`, `AudioEmbedService.js`, `ap-polls.js`, `MusicMeta.js`, `NoteRender.js` | `routes/posts.rs`, `post_body.rs`, `embed.rs`, `interactions.rs`, `poll_view.rs`, `music_meta.rs`, `paid.rs`, `note_render.rs` | `tests/site_pages.rs`, `tests/embed.rs`, `tests/post_services.rs`, parity |
| de wardmodus: een site met guardians toont een bezoeker alleen het profiel; de rest stuurt terug of is een lege 404 | `middleware/ward-profile.js` | `routes/ward_profile.rs` | `tests/site_pages.rs`, parity |
| `/` in PAP: naar het inloggen, het beheer of het account | `server.js` | `routes/pages.rs` | `tests/music.rs`, parity |

Datums schrijft `dates.rs` zoals de views ze kregen: `toLocaleString()`
zonder taal is in Node en-US, met `'nl-NL'` de vorm van ICU, en daarnaast
`formatDate` en `formatDateTime`. Wat V8 deed als een sorteerfunctie NaN gaf
(het archief met een kapotte datum), doet `js::v8_sort` na; de volgorde van
de sleutels van een object (gehele getallen eerst) `js::object_key_order`.

`parity.mjs` kreeg drie profielen: de pagina's van de site (met posts waarvan
de datum kapot, een getal, oudjaar of leeg is, en de sessies van de beheerder,
een lid en een kijker), de wardmodus, en kapotte profiellinks. Het DOM-id van
een albumblok, dat Node met `Math.random()` maakt, zet het script in beide
bodies gelijk (`album-~1`). `ejs2jinja.py` slikt nu de regelovergang na `-%>`
in, zoals EJS.

Stand na ronde 2: 1081 van de 1081 verzoeken gelijk, en 26 bewust anders (die
van stap 2 en 3, en de kapotte profiellinks). De pagina's ook in
Europe/Amsterdam: 68 van 68. 239 Rust-toetsen, npm test 1673/1673.

Wat nog niet meekomt:

- `maybeCrawlThread`: Node haalt bij het bekijken van een post op de
  achtergrond de draad eronder uit het fediverse op. Dat is federatie
  schrijven (stap 5).
- Feeds, sitemap en de rest: ronde 4.
- `ap::text::detect_provider` is een kleinere kopie van
  `embed::detect_provider`; die kan erop gaan steunen.
- `js::json_number` schrijft een geheel getal vanaf 2^53 als float, JavaScript
  tot 1e21 als geheel getal. `interactions::js_numbers` vangt dat daar op,
  `js.rs` zelf nog niet.

### Stap 4, ronde 3: de andere openbare pagina's (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /search?q=`: posts uit `posts_fts` (op voorvoegsel, met `snippet()` en `bm25`), alleen wat de bezoeker mag lezen; een betaalde post met zijn teaser; nummers met een bestand en de post waar ze in staan; optredens als de agenda openbaar is; de vaste pagina's op naam | `routes/search.js`, `PostAccessService.js` | `routes/search.rs` | `tests/public_pages.rs`, parity |
| `GET /search/results`: het live vak, dezelfde render als los fragment, `private, no-store`; korter dan twee tekens een 204 | `routes/search.js` | `routes/search.rs`, `render::render_partial` | idem |
| `GET /tag/:tag`: de openbare posts met die tag (op `tagKey`), ten hoogste 100 | `routes/tags.js`, `ap-core.js` | `routes/listings.rs` | idem |
| `GET /type/:type`, `GET /users/:username` | `routes/types.js`, `routes/users.js` | `routes/listings.rs` | idem |
| `GET /changelog`: `CHANGELOG.<taal>.md`, anders de Engelse, als HTML | `routes/changelog.js`, `MarkdownService.js` | `routes/listings.rs`, `markdown.rs` | `tests/markdown.rs` (de drie changelogs en 30 losse gevallen tegen marked), parity |
| `GET /lang/:code`: de taal in de sessie en op het account, terug naar een pad op deze site; ook in PAP | `routes/lang.js` | `routes/listings.rs` | `tests/public_pages.rs`, parity |
| `GET /cirkel`: uitgelichte accounts en eigen boosts, alleen wat openbaar is, als tijdlijn en grid, met "meer laden"; zonder zulke accounts door naar de posts | `routes/circle.js`, `ap-cirkel.js` | `routes/circle.rs` | idem |
| `GET /pers`: de perskit (premium) | `routes/epk.js` | `routes/premium/epk.rs` | `tests/premium_pages.rs`, parity |
| `GET`, `POST /nieuwsbrief`, `/nieuwsbrief/bevestigen/:token`, `/nieuwsbrief/uitschrijven/:token`: inschrijven met een bevestigingsmail, bevestigen en uitschrijven (premium) | `routes/newsletter.js`, `SubscriberService.js`, `config/mailer.js` | `routes/premium/newsletter.rs`, `subscribers.rs`, `mail.rs` | idem, met een nep-SMTP-server |
| `GET /downloads`, `GET`, `POST /download/:id`, `/download/:id/bestand`: downloads tegen een e-mailadres, met een venster van 15 minuten (audio) | `routes/download.js` | `routes/premium/download.rs` | idem |
| `GET /links`, `/links/go/:i`: link-in-bio met klikteller (premium) | `routes/linkbio.js` | `routes/premium/linkbio.rs` | idem |
| `GET /embed`: de inbedbare speler, zonder `X-Frame-Options` (audio) | `routes/embed.js` | `routes/premium/embed.rs`, `http::security::Removed` | idem |
| `GET /shows`, `POST /shows/notify`: de agenda en "laat het me weten" (premium) | `routes/shows.js` | `routes/premium/shows.rs` | idem |

De routes hangen in `routes/pages.rs` aan de terugvalroute, in de volgorde van
`server.js` en alleen buiten PAP (behalve de taalkeuze). Een route schrijft nu
in de sessie via `PageRequest::session`. De terugvalroute leest de body
(`PageRequest::body`) vóór de poorten, zoals bodyParser, maar alleen op de
paden van een route die hem gebruikt (`premium::reads_body`). `mail.rs` zet
het domein van de ontvanger in kleine letters en punycode, zoals nodemailer
(`Fan@Band.NL` gaat naar `Fan@band.nl`); dat geldt ook voor de resetmail.
`AUDIO_PATH` (standaard `storage/audio`) staat nu in `config.rs`.

Markdown: `markdown.rs` volgt marked 11 met gfm en breaks, op pulldown-cmark:
`<br>` voor elke regelovergang, `&#39;` voor een apostrof, strakke lijsten
zonder `<p>`, `encodeURI` op een link, de GFM-autolinks (url, www, e-mail)
met marked's terugtrekregel, en een lege regel na een HTML-blok. Daarna de
schoonmaak van MarkdownService.sanitize (script, on-attributen, `javascript:`).
Een entiteit in de bron (`&mdash;`) schrijft pulldown als teken en marked
letterlijk; de changelogs hebben er geen.

`parity.mjs` kreeg vijf profielen (zoeken, zoeken met premium en agenda, en
drie voor de Cirkel) en gevallen voor tag, soort, auteur, changelog en taal
in de pagina's van de site, in PAP en zonder federatie. De posts staan voor
het zoeken met de hand in `posts_fts`, zoals `toPlainText` ze schreef. Voor
premium en audio kwamen er zeven `premium: …`-profielen bij, met een
nep-SMTP-server per kant: na de gevallen vergelijkt het script de mails van
Node en Rust (`na()`). Een geval met `hangt` wacht kort en verwacht dat Node
nooit antwoordt; een profiel kan met `rust(db)` alleen de database van Rust
aanpassen; tokens van 48 hextekens worden gelijkgezet.

Stand na ronde 3: 1413 van de 1413 verzoeken gelijk, en 35 bewust anders. In
Europe/Amsterdam de pagina's 225 van 225 en premium 172 van 172. 276
Rust-toetsen, npm test 1673/1673.

Wat nog niet meekomt:

- Een geplakt adres of een handle in de zoekbalk: Node haalt hem voor een
  beheerder op, als post of profiel (`resolveRemoteNote`,
  `resolveRemoteActor`, ook een adres op deze site via `localNoteObject`).
  Dat is een verzoek naar een andere server (stap 5). Tot dan vindt Rust
  niets en zegt de pagina wat Node zegt als het ophalen mislukt.
- De herkeuring van oude Cirkel-rijen zonder zichtbaarheid
  (`recheckCirkelOnce`, shaer-7jkp) haalt ze ondertekend op: ook stap 5.
  Zonder herkeuring blijven die rijen van de Cirkel af, zoals in Node zolang
  de herkeuring niet klaar is.
- Een download leest Rust helemaal in het geheugen in plaats van hem te
  streamen (de crate heeft geen `tokio::fs`, `tokio-util` of `futures`). De
  headers en de bytes zijn gelijk; een groot bestand kost geheugen.
- `OPTIONS` op een pad van één segment waar geen route van is (`/embed` met
  audio uit): Node gaf uit zijn postrouter 200 met `Allow: GET,HEAD`, Rust een
  404. Dat zit in de terugvalroute.
- Een afzender zonder `@` (`smtp_from` leeg, de gebruikersnaam als `from`):
  nodemailer stuurde dat, lettre wil een geldig adres. Rust toont dan de
  foutpagina van de mail.
- Niet getoetst: het verlopen van het downloadvenster van 15 minuten, SMTP
  met STARTTLS of TLS, links in een mail uit `PUBLIC_BASE_URL`, en vreemde
  IDN-domeinen in een adres.

### Stap 4, ronde 4: feeds, sitemap, de vaste en de statische bestanden (bijna klaar)

| Route | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /feed.xml`: RSS 2.0 met de iTunes-velden, posts en open nummers door elkaar, nieuwste eerst | `routes/feed.js` | `routes/feeds.rs` | `tests/feeds.rs`, parity |
| `GET /tracks.xml`: alleen de open nummers, als muziekkanaal | idem | idem | idem |
| `GET /atom.xml`, `GET /sitemap.xml` (404 met `X-Robots-Tag: noindex` als de site niet geïndexeerd wil worden) | idem | idem | idem |
| `GET /manifest.webmanifest`, `/favicon.svg`, `/favicon.ico`, `/sw.js` | `server.js` | `routes/site_files.rs` | idem |
| `/assets`, `/media` (met de PAP-poort voor geschorste accounts), `/themes/:id/:version/:file` | `server.js` (express.static, `res.sendFile`) | `routes/static_files.rs` | `tests/static_files.rs`, parity |
| `/media/thumb/:w/*`, `/img/a/:w`: verkleinen naar WebP | `server.js`, `ThumbnailService.js` | `routes/static_files.rs` (alleen de redirect) | idem |

Ze hangen waar Node ze hing: de feeds voor de Cirkel, de vaste bestanden
achter de posts (hun namen zijn gereserveerde slugs), en geen van alle in
PAP. `/robots.txt` heeft in Node geen route: de 404-pagina, in Rust ook.

- `new Date(v)` op een tijd uit de database zonder zone leest Rust als UTC
  (`js::db_date_parse`), Node als lokale tijd: het verschil dat al in de rest
  van Rust zit. Parity draait beide servers in UTC; `tests/feeds.rs` legt het
  Rust-gedrag vast.
- Een datum die niet te lezen is, laat Atom en de sitemap in Node gooien
  (`toISOString`, de 500). Rust geeft dezelfde 500; in de ontwikkelmodus staat
  de stack van Node in de body, dus parity vergelijkt daar alleen de status.
- `short_name` in het manifest is `title.slice(0, 12)`. Valt die snede in een
  emoji, dan schreef `JSON.stringify` de losse helft als `\udXXX`; Rust doet
  dat na (`site_files::short_name_json`).
- `parity.mjs` kreeg de profielen `feeds` en `feeds, kapot`, en
  feedgevallen in PAP, achter de proxy en over de kapotte datums van de
  pagina's.
- De statische bestanden volgen send 0.19: een zwakke ETag uit grootte en
  mtime (afgerond op een milliseconde, zoals Node), Last-Modified, de 304
  (`fresh`), één bereik als 206 (`range-parser` met `combine`), de 301 voor
  een map zonder slash, en `None` (door naar de rest van de app) waar send een
  fout gaf: niet gevonden, buiten de map, een verborgen bestand, niet te
  decoderen, een 412 of een 416. Ze hangen voor de rest van de terugvalroute
  en zien het pad mét slash aan het eind (`http::normalize_path` haalt die
  voor de andere routes weg). `ASSETS_DIR` (standaard `src/assets`) en
  `MEDIA_PATH` staan in `config.rs`. Profiel `statische bestanden`, en een
  paar gevallen in productie (een jaar cache, `/media` immutable) en PAP.

- `/og/:slug.png` (`routes/og.js`, `services/OgImageService.js`): getekend op
  1200x630 als PNG met `resvg` en `src/assets/fonts/fraunces-og.ttf`, met
  de paletten uit `ThemeService`. Rust leest eerst de gedeelde schijfcache
  `<data>/og/<sleutel>.png` (en schrijft atomisch terug bij een misser),
  zodat kaarten die Node al tekende byte voor byte gelijk blijven. Alleen
  buiten PAP, vóór de wardpoort; onbekende sites geven een lege 404.

Wat nog niet meekomt in ronde 4:

- Verkleinen (`/media/thumb`, `/img/a`): Rust stuurt altijd naar het
  origineel, wat Node ook deed als sharp faalde. Klopt de breedte of de
  handtekening niet, dan de 400, zoals in Node. Hoort bij stap 6 (media).
- Bij een 412 of 416 hingen in Node de headers die send al gezet had (ETag,
  Last-Modified, Cache-Control) nog aan de 404 erna; in Rust niet.
- Een bestand gaat in zijn geheel (of het gevraagde bereik) door het
  geheugen, niet gestreamd.

### Stap 5, ronde 1 tot en met 5: transport, federatie, OAuth en C2S (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| Transport, HTTP-signatures, SSRF-poort en sleutelcache | `ap-transport.js`, `ap-key-cache.js`, `ap-signers.js` | `ap/transport.rs`, `ap/key_cache.rs`, `ap/signers.rs` | `tests/ap_transport.rs` |
| Uitgaande bezorging, wachtrij, backoff en offline-herkenning | `ap-transport.js` | `ap/delivery.rs` | `tests/delivery.rs` |
| `ALL /owa/token`, `POST /owa/login`, `GET`/`POST /magic` (`owaMagicLimiter`, `pages/owa-consent`) en `?zid=` | `routes/openwebauth.js`, `OpenWebAuthService.js`, `pages/owa-consent.ejs` | `routes/owa.rs`, `templates/pages/owa-consent.html` | `tests/owa.rs` |
| `POST /ap/users/:slug/inbox`, `POST /ap/inbox` (`apInboxLimiter`, 1 MB AP-JSON-limiet) en `deliverHere`-loopback | `routes/activitypub.js`, `ap-inbox.js`, `ap-forget.js`, `ap-polls.js`, `ap-timeline.js`, `conversation-key.js`, `HtmlSanitizerService.js`, `EmbedResolver.js`, `guardianship/*`, `door.js`, `door-watch.js` | `routes/inbox.rs`, `ap/inbox.rs`, `ap/forget.rs`, `ap/polls.rs`, `ap/timeline.rs`, `ap/conversation_key.rs`, `html_sanitize.rs`, `ap/cards.rs`, `ap/guardianship.rs` | `tests/inbox.rs` |
| Uitgaande publicaties, reacties, blokkades, WebFinger, verhuizing, draadopvraging en `/follow`, `/follow-qr.png`, `/door`, `/migration`, `/moves` | `ActivityPubService.js`, `ap-following.js`, `ap-reactions.js`, `BlocklistService.js`, `MigrationService.js`, `routes/activitypub.js` | `ap/publish.rs`, `ap/following.rs`, `ap/reactions.rs`, `ap/blocklist.rs`, `ap/migration.rs`, `routes/ap_extra.rs` | `tests/publish.rs` |

Punten uit ronde 2, 3 en 4:

- **OpenWebAuth** is helemaal overgezet: `ALL /owa/token` accepteert zowel
  `Signature` als `Authorization: Signature`, geeft een eenmalig PKCS#1 v1.5
  versleuteld token af en deelt het token-inwisselslot (`owa_tokens`) met
  Node; `POST /owa/login` en `?zid=` webfingeren alleen binnen dezelfde host
  (zonder sessie-identiteit te zetten); `GET`/`POST /magic` rendert
  `pages/owa-consent.html` zonder `site`-context (zoals voor `resolveSite` in
  `server.js`), haalt het token met `X-Open-Web-Auth` op dezelfde origin op en
  telt 20 pogingen per uur per site-slug (`owaMagicLimiter`).
- **Uitgaande bezorging** (`ap/delivery.rs`): ondertekende `POST` (`Signature` +
  `Digest`) over `safe_fetch`, schorsing- en PAP-moderatiecheck (`hide`/`delete`),
  intrekken van onbezorgde `Create`/`Update` bij een `Delete`, per-inbox en
  per-host backoff (1..1440 min, vervallen na 5 dagen), en offline-herkenning
  over meerdere falende servers zonder pogingen te verhogen.
- **Binnenkomende S2S-inbox** (`routes/inbox.rs`, `ap/inbox.rs` en
  onderliggende diensten): aparte `apInboxLimiter` (120/min/IP, behouden onder
  `ap_gate`), PAP-schorsing/blocklist, doorgestuurde objecten ophalen met
  per-lane 30/min-budget en misser-cache, `Follow`/`Undo`/`Accept`/`Reject`
  (inclusief bibliotheek, deuren, Funkwhale-Accept-terugval en eigenaar-/voogdijpoort),
  `Create`/`Update`/`Like`/`Announce`/`Delete`/`Flag`/`Move` (inclusief
  peilingstemmen, quote-/oEmbed-kaarten en `forget_actor`), `Offer`/FEP-633c-voogdij
  en directe `deliverHere`-loopback voor lokale sites.
- **Uitgaande acties & extra S2S/publieke routes** (`ap/publish.rs`,
  `ap/following.rs`, `ap/reactions.rs`, `ap/blocklist.rs`, `ap/migration.rs`,
  `routes/ap_extra.rs`): WebFinger-resolutie, `follow_actor` / `unfollow_actor` /
  `remove_follower` / `gate_outgoing_follow`, `block_target` / `unblock` met
  `Block`/`Undo(Block)` en domeinopschoning, `deliver_create` / `deliver_update` /
  `deliver_delete` / `deliver_actor_update` / `resync_featured_pins`,
  `deliver_reply` / `deliver_outbox_delete`, `send_interaction` (met stabiele
  activity-id's uit `ap_sent_reactions`), `send_report`, `move_account`,
  `get_thread` / `get_chain` / `resolve_remote_note`, `refresh_stale_displays_soon`
  op verrijkte `/followers`- en `/following`-antwoorden, plus de routes `/follow`,
  `/follow-qr.png` (600x600 PNG via `qrcode` + `resvg`), `/door`, `/migration`
  en `/moves`.
- **OAuth 2.0 en alle C2S-eindpunten** (`oauth.rs`, `routes/oauth.rs`,
  `templates/pages/oauth-consent.html`, `ap/conversation_key.rs`, `ap/starter.rs`,
  `ap/c2s.rs`, `routes/c2s.rs`): OAuth-discovery, dynamische clientregistratie
  (RFC 7591), PKCE `/oauth/authorize` (met toestemmingsformulier), `/oauth/token`
  en herroeping, `POST /ap/users/:slug/outbox` (Note, direct bericht met
  starter, Like, Announce, Undo, Delete, Flag, Move, Update, Follow, Question en
  peilingstem, en guardian-acties), `GET /inbox` (met `?changes=1`, `?since`,
  `?before` en `?random=1`), `/conversations`, `/liked`, `/messages`,
  `/blocked`, `/follow-requests`, `/sent-follow-requests`, `/queues/*`, `/log`,
  `/card`, `/thread`, `/object`, `/chain`, `POST /actors/refresh`,
  `POST|DELETE /identityProofs`, `PUT|DELETE /door`, `GET|PUT /openDoors` en
  `POST /uploadMedia`.
- Stand na ronde 5 (stap 5 klaar): `parity.mjs` 1678/1678 gelijk en 35 bewust anders;
  Rust 338 tests in 30 suites geslaagd zonder waarschuwingen.

### Stap 6, ronde 1: media-verkleining, LiveSocket en Guardian PWA (bezig)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| `GET /media/thumb/:w/*`, `GET /img/a/:w` en `to_webp` | `ThumbnailService.js`, `ImageWebpService.js` | `thumbnails.rs`, `ap/transport.rs` (`safe_fetch_remote_media`) | `tests/guardian_live.rs` |
| `GET /ws/views` (Origin, sessie en heartbeat) | `LiveState.js`, `LiveSocket.js` | `live.rs` | `tests/guardian_live.rs`, `live::tests` |
| Guardian PWA (`/guardian/*`) | `routes/guardian.js`, `pages/guardian.ejs`, `partials/{note-body,quote-card}.ejs` | `routes/guardian.rs`, `note_render.rs`, `templates/pages/guardian.html`, `templates/partials/{note-body,quote-card}.html` | `tests/guardian_live.rs` |

- **Thumbnails en afbeeldingsproxy** (`thumbnails.rs`, `ap/transport.rs`):
  `ffmpeg` (`lanczos` naar WebP met concurrency-limiet 3 en 20s timeout),
  overslaan van GIF/geanimeerde WebP (`302`), SSRF-bestendig ophalen via
  `safe_fetch_remote_media` en HMAC-verificatie op `/img/a/:w`.
- **LiveSocket** (`live.rs`): WebSocket-upgrade op `GET /ws/views` met
  Origin-check (`check_ws_origin`), `allowed`-controle (PAP en niet-PAP),
  1s polling op `live_revisions`, 25s ping/pong heartbeat en hercontrole op
  verlopen sessies of gewijzigde rechten.
- **Guardian PWA** (`routes/guardian.rs`): alle `/guardian/*`-routes inclusief
  manifest, SVG-icoon, long-poll `/guardian/api/state?wait=`, acties op
  volgverzoeken/offers/gated settings en voogdijbeheer via `ap/guardianship.rs`
  en `ap/publish.rs`.
- Stand na stap 6, ronde 1: `parity.mjs` 1696/1696 gelijk en 35 bewust anders;
  Rust 344 tests in 31 suites geslaagd zonder waarschuwingen.

### Stap 6, ronde 2: `/account`, vertrek, acteur en PAP-beheer (klaar)

| Route of laag | Uit | Rust | Toetsen |
|---|---|---|---|
| `/account`, profiel, taal, site, links, OAuth-intrekking, wachtwoord, avatar en PAP-volgverzoeken | `routes/account.js`, `AccountSessions.js`, `PlatformIcons.js`, `pages/account.ejs` | `routes/account.rs`, `oauth.rs`, `platforms.rs`, `session.rs`, `templates/pages/account.html` | `tests/account_pap.rs`, `parity.mjs` |
| `/account/actor/*` (instellingen, verhuizen, volglijst CSV in/uit) | `routes/pap-actor.js`, `ArchiveImportService.js` (`importFollowing`), `partials/pap-actor-settings.ejs` | `routes/pap_actor.rs`, `archive_export.rs`, `templates/partials/pap-actor-settings.html` | `tests/account_pap.rs`, `parity.mjs` |
| `/account/delete*` en `/account/download/:what(posts\|data)` | `routes/pap-departure.js`, `PapDeparture.js`, `MemberDownload.js`, `ArchiveExportService.js`, `pages/{pap-delete,pap-deleted}.ejs` | `routes/pap_departure.rs`, `pap_departure.rs`, `archive_export.rs`, `templates/pages/{pap-delete,pap-deleted}.html` | `tests/account_pap.rs`, `parity.mjs` |
| PAP `/admin/*` (beheer, moderatie, audit, opslag, community en statistieken) | `routes/pap-admin.js`, `PapAccounts.js`, `PapAudit.js`, `PapActivity.js`, `PapModeration.js`, `PapStorage.js`, `PapCommunity.js`, `PostDeletion.js`, `pages/pap-admin.ejs`, `partials/pap-*.ejs` | `routes/pap_admin.rs`, `pap.rs`, `templates/pages/pap-admin.html`, `templates/partials/pap-*.html` | `tests/account_pap.rs`, `parity.mjs` |

- **Accountbeheer** (`routes/account.rs`, `platforms.rs`, `oauth.rs`):
  profielupdates met sessie-sync, taalwissel, site-gegevens en profiellinks,
  OAuth-tokenintrekking, wachtwoordwissel met `end_sessions_of`,
  avataruploads met `pap_media_owners` en schorsingscontrole, plus PAP
  inkomende/uitgaande volgverzoeken.
- **Acteur & CSV** (`routes/pap_actor.rs`, `archive_export.rs`):
  `ap_aliases` (max. 5 handles/URLs met WebFinger-resolutie) en
  `approve_followers`, accountverhuizing, en volglijst-CSV export en import.
- **Vertrek & archief-ZIP** (`pap_departure.rs`, `archive_export.rs`):
  beheerder- en voogdijcontroles, 14-daagse `closing_gate`, annuleren en
  direct wissen met `pap_departed` en sessieregeneratie, plus deterministische
  store-only ZIP-streaming zonder tijdelijke bestanden voor `posts` en `data`.
- **PAP-beheerconsole** (`pap.rs`, `routes/pap_admin.rs`):
  beheerders vs. moderatoren, accountaanvragen en schorsingen, meldingen met
  `warning`/`hide`/`delete`, cursor-gepagineerde audit en activiteit,
  opslagoverzicht en thumbnail-cache legen, communitypagina en statistieken.
- Stand na stap 6, ronde 2: `parity.mjs` 1740/1740 gelijk en 35 bewust anders;
  `cargo test` 348 tests (`174` unit + `174` integratie in 29 testbestanden)
  geslaagd zonder waarschuwingen.

### Stap 6, ronde 3: beheerpanel, instellingen, SEO, stats, paid en push (klaar)

Niet-PAP `/admin/*` en `/push/*` draaien in Rust, achter dezelfde poorten en met
hetzelfde html- en json-gedrag als Node (`test` in `cargo test` plus end-to-end
vergelijking in `parity.mjs`).

- **Admin-kern, gebruikers en sites** (`routes/admin_common.rs`, `admin.rs`,
  `admin_users.rs`, `admin_sites.rs`, `themes.rs`): `/admin` (`god`/`kijker` vs.
  `my-site` voor site-eigenaren), `/admin/handleiding`, gebruikersbeheer met
  rolwisseling zonder eigen demotie en atomaire accountverwijdering, sitebeheer
  met gereserveerde slugs, palet/accent/thema-keuze, `make-primary`, `feed_view`
  en WebP-foto-upload via `read_image_multipart`.
- **Instellingen, SEO, MusicBrainz en statistiek** (`routes/admin_settings.rs`,
  `admin_seo.rs`, `admin_stats.rs`, `musicbrainz.rs`, `stats.rs`): instellingen
  inclusief hero-upload, SMTP, footer-nieuwsbrief en AP-modus; SEO met
  MBID-validatie en rate-limited `MusicBrainz` lookup/terugweg; cookie-loze
  statistiekoverzichten met IP-uitsluiting.
- **Updates, Patreon, betaalde posts, EPK, nieuwsbrief, shows en Web Push**
  (`routes/admin_updates.rs`, `admin_patreon.rs`, `admin_paid.rs`,
  `admin_extras.rs`, `routes/push.rs`, `patreon.rs`, `paid.rs`, `push.rs`):
  versie- en gitstatus, Patreon-ontkoppeling en Ed25519 SPKI-verificatie,
  AES-256-GCM geheimen met `ring` voor `/admin/paid` zonder geheimen naar
  templates te lekken, EPK/nieuwsbrief/agenda en VAPID P-256 + RFC 8291
  payload-encryptie voor `/push/*`.
- **Parity-details (`render.rs`, `admin_seo.rs`, `admin_updates.rs`,
  `admin_common.rs`)**: `audio_tracks` volgt net als in Express `resolveSite`
  de hoofdsite ook wanneer een subroute `data.site` overschrijft;
  `app_version` op `/admin/updates` leest `package.json` uit de app-map;
  `json_reply` gebruikt `Reply::json` voor Express-ETags en `If-None-Match`.
- Stand na stap 6, ronde 3: `parity.mjs` 1793/1793 gelijk en 35 bewust anders;
  `cargo test` 353 tests (`175` unit + `178` integratie in 30 testbestanden)
  geslaagd zonder waarschuwingen.

### Bewuste verschillen

- **Hoofdletters in paden.** Express matcht zonder op hoofdletters te letten
  (`/.WELL-KNOWN/webfinger` werkt in Node); axum niet. Nog te beslissen of
  `normalize_path` de vaste segmenten in kleine letters zet.
- **Instellingen** (`app_settings`) worden per verzoek gelezen. Node bewaarde
  ze in een cache die alleen zijn eigen `setSetting` bijwerkte; Rust ziet een
  wijziging door een ander proces dus meteen.
- **Een databasefout in ontwikkeling** toont de melding geëscaped in `<pre>`;
  Node toonde de stack ongeëscaped. Hetzelfde voor een slug die niet te
  decoderen is (`/ap/users/%E0`): 400 in beide, in ontwikkeling zonder stack.
- **Ondertekende verzoeken** op `/ap/notes/:id`, de replies, de outbox, `/migration`
  en de muziekcollecties (`/tracks`, `/playlists/:id`), plus **OpenWebAuth**,
  **uitgaande bezorging**, **binnenkomende S2S-inbox**, **uitgaande AP-acties**,
  **OAuth 2.0** en alle **C2S Bearer-eindpunten**: stap 5 (ronde 1 tot en met 5)
  is helemaal overgezet. `verify_request` haalt zo nodig de publieke sleutel op
  (met SSRF-poort, sleutelcache en optionele 401/403-ondertekening), controleert
  RSA-SHA256 en `Date`-venster, en laat volgers, guardians, DM-ontvangers en
  `moved_to`-instanties (FEP-1580, inclusief rauwe inhoud en gesloten tracks)
  door of weert geblokkeerde actors (`404` / lege outbox).
- **Een onleesbare datum** liet `buildNote` of de track-Create een RangeError
  gooien, en een citaat- of linkkaart met `media` dat geen array is een
  TypeError. Op `/ap/notes/:id`, de outbox, `/tracks` en `/playlists/:id`
  (async routes in Express 4) bleef het verzoek dan hangen; Rust geeft een
  500. De synchrone routes (featured, `/library`, `/tracks/:id`,
  `/playlists`) gaven in beide een 500. Op een verrijkte `/playlists` had Node
  dan al `Vary: Prefer` gezet; de 500 van Rust heeft die header niet.
- **`POST /owa/login` zonder `PUBLIC_BASE_URL`:** bij een onbekende handle gooit
  Node `new URL(terug)` in een async handler zonder vangnet, waardoor het
  verzoek in Express 4 blijft hangen; Rust valt netjes terug met `?owa_error=1`.
- **Een fout in `POST /auth/reset-request`** (een `email` die geen tekst is,
  de database) liet het verzoek in Node hangen: de route was async, en
  Express 4 vangt daar niets. Rust geeft de foutpagina. Node-kant:
  shaer-r4ib.
- **Een optie in een peiling die `__proto__` of `toString` heet** las in Node
  een veld van Object.prototype als stand. Rust telt gewoon.
- **Een JSON-body die niet te lezen is** gaf in Node op elk pad een 400:
  bodyParser draaide voor alles. Rust leest een body alleen op de routes die
  hem gebruiken (nu `POST /auth/login`); op de rest volgt dat met die routes.
- **Het sessieblok.** express-session rekende `originalMaxAge` na elk
  verzoek opnieuw uit (`expires - Date.now()`), zodat hij soms een
  milliseconde zakte; Rust houdt hem vast. Een cookieblok dat express-session
  niet zelf schreef (een `originalMaxAge` als tekst, een `sameSite` die
  cookie niet kent) liet Node gooien of vastlopen; Rust slaat het over.
- **Waarden die er niet horen te staan.** Waar Node gooide op data van het
  verkeerde soort, geeft Rust iets redelijks: `escape()` in AudioEmbedService
  op een getal (Rust: de tekst, zoals `String()`), `tracks` die geen lijst is
  (de shortcode blijft staan, een playlist telt als leeg), een boolean of
  object als query-parameter voor better-sqlite3 (NULL), een
  `content_rendered` die een getal is (tekst), `posts.tags` als JSON die geen
  lijst is (de pagina zonder tags), een `mediaType` die een getal is in de
  media van een reactie. Zonder sleutel voor betaalde
  posts (PAID_SECRET te kort en `.paid-secret` niet te schrijven) gaf Node een
  500; Rust ontgrendelt dan niets.
- **Datums** leest `js::date_to_iso` zoals V8 de vormen die in de database
  staan (ISO 8601 en `2026-03-01 12:00:00`). Wat V8's oude parser verder nog
  slikt ("March 1, 2026") geeft in Rust geen datum.

### In Rust gerepareerd, in Node nog niet

Fouten in Node die Rust niet overneemt (Robin, 10-12-2026: "fix only in rust
for now"). `parity.mjs` markeert deze gevallen met `bewust` en toont welke
velden verschillen, zonder ze als fout te tellen. De Node-kant staat als
issue in shaer-frontend: het lek als `shaer-gbyz` (P1), de tijd en de byline
als `shaer-o4xw`. Is Node gerepareerd, dan gaat de markering weg.

- **Een openbare collectie leende van een post die niet openbaar is.**
  `uitgavePost` nam de nieuwste gepubliceerde post die de playlist als zijn
  ene muzikale eenheid insluit, zonder te kijken naar `fan_only`,
  `ap_visibility` of `paid`. Een fans-only of direct bericht gaf dan zijn
  titel en tekst aan `/playlists/:id`, aan de stub in een verrijkte
  `/playlists` en (als album) aan elke track erop; een betaalde post zonder
  excerpt zijn hele lijf, ook wat achter de betaalmuur staat.
  `/posts/:id/tracks` gaf de collectie van een fans-only post gewoon, en
  `trackHostPosts` liet een open track naar een fans-only post wijzen (zijn
  slug in `url`, zijn id in `context`), terwijl `/ap/notes/:id` het bestaan
  van zo'n post voor een vreemde juist verbergt. Rust leent alleen van een
  post die iedereen mag lezen, en van een betaalde post alleen de teaser die
  zijn Note ook toont (en de hashtags daaruit).
- **Een tijd uit de database zonder zone is UTC.** SQLite schrijft
  `CURRENT_TIMESTAMP` in UTC (`2026-03-01 10:00:00`), en `toISO` leest hem
  zo voor de antwoorden. Maar `new Date()` las die vorm als lokale tijd, voor
  posts, tracks, albums en de aanmaakdatum van een site op de actor. Op een
  server in CET stond zo alles een uur naast zijn moment, en een post naast
  een antwoord uit dezelfde seconde. Rust leest elke databasetijd als UTC
  (`js::db_date_parse`); tijden van buiten (een poll-`endTime`, een citaat)
  houden de regel van V8. `parity.mjs` draait daarom met `TZ=UTC`, waar beide
  hetzelfde lezen.
- **De byline in de outbox van de hoofdsite wees naar `/user/<slug>`.**
  `selfAuthor` herkent de hoofdsite aan `primary_slug` op de rij, en de
  outbox gaf de kale rij uit `publicSite` mee. De pagina `/user/<slug>`
  bestaat sinds één eigenaar per instance niet meer; de actor zei al `/`.
  Rust zet `primary_slug` erop, zoals de actor-route.
- **Het pad van een pagina onder een router.** `renderPage` gaf `req.path`
  als `currentPath` door, en in een gemounte router (`/auth`, `/admin`,
  `/search`, `/account` ...) is dat het pad zonder het mountpunt. Zo wees de
  canonical en `og:url` van `/auth/login` naar `/login` (een 404), stuurde de
  taalwissel daarheen terug, en kregen `/search`, `/account` en het beheer
  geen `noindex`, terwijl shell.ejs die juist uitsluit. Rust geeft het hele
  pad. `/auth/admin` kreeg in Node toevallig wel `noindex` (want `/admin`);
  dat houdt Rust, de inlog van de beheerder hoort niet in een zoekmachine.
  Sinds ronde 3 geldt hetzelfde voor `/search`, `/tag`, `/type` en `/users`:
  in Node kregen de tag-, soort- en auteurpagina's zo `index,follow`, en het
  tabje onderaan stond verkeerd (bottom-tab.ejs zet "zoeken" aan op `/search`,
  `/tag/` en `/type/`, maar zag `/` of `/livemusic`; op `/search` stond "home"
  aan, met `aria-current`). `parity.mjs` zet de uitvoer van Node op die
  plekken gelijk, ook de robots-regel en het actieve tabje, en toont het
  geval met `≈ req.path`. Node-kant: shaer-coq7.
- **`?owt[]=` stuurde naar zichzelf door, eindeloos.** qs las `owt[]=x` als
  token (een array is waar), en de middleware haalde daarna alleen de sleutel
  `owt` zelf uit de URL. Rust haalt alles weg wat qs als `owt` of `zid` las.
  Node-kant: shaer-r4ib.
- **Een kapotte `profile_links` gaf een 500 op elke pagina met de
  profielkop** (de voorpagina, het archief, een post, het wardprofiel).
  `profile-header.ejs` las een element dat `null` is als `null.platform`, en
  geldige JSON die geen lijst is liet `forEach` vallen. De beheerroute schrijft
  zulke rijen niet, een import of handwerk wel. Rust neemt alleen een lijst en
  slaat een element zonder platform over. Node-kant: shaer-5jer.
- **Een null in `media_json` van een remote post gaf een 500 op de hele
  Cirkel.** `coverMedia` in circle.js dwong af dat de media een lijst zijn,
  niet wat erin staat, en las dan `m.url` van elk element. Eén post van een
  andere server met `[null]` legde `/cirkel` en "meer laden" plat, net als
  het `"[]"`-geval dat de comment daar beschrijft. Rust slaat een element
  zonder url over. Node-kant: shaer-bxby.
- **`/embed` liet een tracktitel met `</script>` uit het script breken.** De
  view zette de tracks met `JSON.stringify` in een `<script>`, en dat
  ontsnapt geen `<`: een XSS op de speler die juist in andermans iframe
  staat. Rust schrijft `<` als `\u003c`. Node-kant: shaer-ti9c.
- **Een e-mailveld dat geen tekst is liet `POST /nieuwsbrief` en
  `/shows/notify` hangen.** Een herhaald veld of JSON met een getal liet de
  controle gooien in een async route, en Express 4 antwoordt dan nooit. Rust
  geeft de foutpagina. Node-kant: shaer-hu66.
- **`/links` viel om op een kapotte `profile_links`** (geen lijst, of een
  null erin), net als de profielkop. Rust toont dan geen links of slaat het
  element over; de nummers van `/links/go/:i` blijven gelijk. Node-kant:
  shaer-5jer.

### Gevonden in Node, overgenomen en nog te beslissen

- **Node herschrijft data bij het opstarten.** `server.js` draait eenmalige
  bewerkingen, zoals `hashtag-backfill.js`, dat de hashtags uit de tekst in
  `posts.tags` zet. In de parity-toets ziet Rust dus rijen die Node al
  aangepast heeft. Op een bestaande installatie is dat al gebeurd; voor een
  verse installatie hoort het bij stap 8.
- **De `rsa`-crate** heeft een openstaand advies (RUSTSEC-2023-0071, timing bij
  het ontsleutelen en ondertekenen). Nu maakt Rust er alleen sleutels mee; bij
  het ondertekenen (stap 5) opnieuw kiezen.

### Bijgehaald vanaf `main` (31 commits, Ronde A)

`origin/main` is eenrichtingsverkeer samengevoegd in `wip/rust-rewrite` (`main` is
ongewijzigd gebleven). Alle schema-, i18n-, fixture-, template- en codewijzigingen
voor de stappen 1 tot en met 4 zijn overgezet:

- **Stappen 1 t/m 4 (afgerond in deze sync):**
  - Fixtures en data vernieuwd vanuit `main` (`schema.sql`, `i18n.json`,
    `post-services-cases.json`, `markdown-cases.json`, `embed-cases.json`,
    `context.json`, `platforms.json`) en `templates/` opnieuw gegenereerd
    (`post.html`, `fedi-node.html`, `reply-editor.html`, `shell.html`).
  - Mede-gebruiker reactie-attributie (`interactions.rs`) en `reply_uris`
    deduplicatie (`ap/thread.rs`), plus alleen-vrienden fallback in
    `build_reply_note` (`ap/note.rs`).
  - `Vary: Authorization` en `Cache-Control: private, no-store` via
    `Reply::vary` en `ap::send_ap` wanneer een `Authorization`-header is meegegeven.
  - PAP-vertrek en opgeheven sites (`pap_closing_at`, `pap_departed`):
    zichtbaarheid en `address_of` in `sites.rs`, `oauth.rs`, `ap/actor.rs`,
    `routes/actor.rs`, `routes/webfinger.rs`, `render.rs`, `routes/pages.rs`,
    `routes/guard.rs` (`closing_gate`), `routes/signup.rs` en `routes/auth.rs`.
  - Wachtwoordherstel: `resetLimiter` (10 pogingen per 15 minuten),
    `endSessionsOf` (sessies, `oauth_tokens` en `oauth_codes` wissen) en
    niet-blokkerend verzenden via `tokio::spawn`.
  - Gerelateerde berichten (`related-posts.js`) en `cirkel-card` logica in
    `ap/text.rs`, `routes/circle.rs` en `routes/posts.rs`.
  - Ward-PWA is op `main` verwijderd; Rust had deze route niet (wel blijft
    `ward_profile.rs`).

- **Doorgeschoven naar latere stappen:**
  - **Stap 5 (Federatie schrijven):** `acting-user.js` (`actingAs`, `mayActAs`),
    `ap-signers.js` (`signerInAudience`, `noteOwners`), `ap-key-cache.js`,
    `ap-transport.js` / `ap-inbox.js` (`asksForSignature`, `DEREF_BUDGET`,
    `inReplyTo`-check, loopback HTTP-signing), `ap_outbox.reached` + edit/delete
    bezorging, `ap_sent_reactions` + `ap-forget.js` (`forgetActor`, `dropBoosts`),
    `reportMessage`, `mentionedPeople`/`leadingMentions`, co-user lokale bezorging,
    `ap-timeline` `papMessageVisible` voor directe berichten en het
    capabilities-endpoint.
  - **Stap 6 (Beheer, dashboard en downloads):** `routes/pap-departure.js` en
    `services/PapDeparture.js` (`/account/delete`, `/account/download`,
    `accountDeletionLimiter`), `AccountSessions.endSessionsOf` op
    `/account/password`, `ArchiveExportService`/`MemberDownload`, `ArchiveImportService`,
    `routes/guardian.js`, dashboard-mentions op `/fediverse/:id/edit`, OAuth-metadata
    `account_deletion_endpoint` + `/oauth/authorize` `papSiteMuted`-controle,
    en `papMessageVisible` in `inbox.rs` voor het dashboard.
  - **Stap 7 (Achtergrondwerk):** `startDepartures()` timer in `server.js`.
  - **Stap 8 (Schema):** migraties voor `users.pap_closing_at`, `users.pap_delete_at`,
    `sites.gate_account_delete`, `pap_departed`, `ap_sent_reactions` en
    `ap_outbox.reached` (`schema.sql` zelf is al opnieuw gegenereerd).

### Bijgehaald vanaf `main` (Ronde B, 23-12-2026)

Acht onderwerpen van `main` die na de vorige ronde kwamen. Per onderwerp een
toets in `rust/tests/` naar die van Node, en waar het over HTTP zichtbaar is
gevallen in `parity.mjs`.

- **Volgverzoeken voor een guardian (shaer-rfp1, shaer-hyak).** De wachtrijen
  `queues/follows`, `queues/outgoing-follows` en `queues/wards` dragen de
  stand (`shaer:approvals`, `shaer:guardianCount`, `shaer:threshold`,
  `shaer:myVote`) en wie het kind is (`shaer:wardHandle`); een guardian ziet
  ook wat een lokaal kind wil volgen, met het kind als actor. Een antwoord loopt
  langs elke weg door `inbox::answer_follow_request`: de app (C2S
  `Accept`/`Reject` op een verzoek-id, 202, 409 `already_decided`, 403
  `not_a_guardian`, en een onbekend id valt door naar de adoptie), de PWA (beide
  paden, `api/follow` en `api/outgoing-follow`) en een guardian op een andere
  server (`shaer:followApproval`, nu ook voor wat het kind wilde volgen). Twee
  dingen die Node al deed en Rust niet: de outbox-POST antwoordt met
  `ok: true`, en een niet-lege wachtrij krijgt een ETag en 304
  (`sendMaybe304`). Toets: `tests/guardian_follow.rs`; parity: "Guardian:
  volgverzoeken beantwoorden".
- **Een direct bericht blijft uit de outbox (shaer-5c9y).** De outbox, het
  herzenden van vastgezette posts en de omleiding van `/:id` naar de noot
  toetsen `openbaar_sql` (nu in `klonkt_storage::access_sql`, zodat ook
  `ap-model` en `federation` hem lezen) in plaats van alleen `fan_only`, en
  opslaan in de editor laat een direct bericht `fan_only`. Toets:
  `tests/direct_after_edit.rs`; parity: "Direct bericht zonder fan_only".
- **Een geplande betaalde post federeert alleen de teaser (shaer-f6zy).** In
  Rust lazen `deliver_create` en `deliver_update` de hele rij al zelf, dus de
  planner kon niets vergeten; alleen de toets ging mee
  (`tests/scheduled_delivery.rs`: teaser, stil blijft stil met zijn tags,
  direct gaat niet naar volgers, en een bijwerking leest de nieuwe teaser).
- **Een vervallen Patreon-koppeling maakt een post niet openbaar
  (shaer-1bdd).** Is de premium-laag dicht, dan houdt opslaan `fan_only`,
  `paid`, `paid_min_cents` en het plan (status en `publish_at`) van de post;
  met een geldige koppeling beslist het formulier zoals altijd. Toets:
  `tests/premium_lapsed.rs`.
- **Een emoji-domein dat de URL-parser weigert (shaer-21r2).** Net als Node 20
  weigert de `url`-crate een domein met een ZWJ in de punycode
  (`xn--1ug26vqu9rgp9h.is.wildenvrij.nl`: `IdnaError`). `http::request::host_of`
  en `origin_of` zijn `SiteHost.js`: eerst de parser, en alleen voor een
  http(s)-adres met een `xn--`-label een strenge eigen lezing (geen
  gebruikersnaam, geen spatie, poort tot 65535). Ze staan nu in de
  CSRF-controle, `Origin::of`, de origincontrole van de live-verbinding, de
  volgpagina, de handle van een ward en in de guardian-PWA, de
  archiefexport, de passkey-rp en de hosts van de handtekening; `?owt=` en
  `?zid=` lezen pad en query tegen `https://localhost`. Onderweg viel op dat
  de wardhandle de poort twee keer kon dragen; dat is mee rechtgezet.
  Toetsen in `http/src/request.rs`; parity: "Emoji-domein".
- **PAP: laatste activiteit telt het app-gebruik (shaer-yomp).** Nieuwe tabel
  `account_app_use` (in `schema.rs` en `schema.sql`), hoogstens eens per
  minuut geschreven door `verify_bearer`, alleen voor een verzoek dat
  doorgaat; `pap_directory` neemt hem en `oauth_tokens.last_used_at` mee, en
  vertrek wist hem. Toets: `tests/pap_app_use.rs`.
- **Het dashboard per item (shaer-1lt4, shaer-510y).** Tabel `live_events`
  met de triggers op `ap_timeline` en `ap_my_reactions` (opgeruimd na tien
  minuten), `live_events()` met cursor en overflow boven 200, de
  `/news/preview/revisions?since=` met `seq`, `events` en `overflow`, en een
  frame van de live-verbinding dat ze meestuurt. Een Krant-item draagt
  `liveHash` over precies de velden van Node; daarvoor krijgt elke rij nu
  `liked` en `boosted` als boolean, blijft een lege `content` null en draagt
  `fediMedia.embed` ook titel en plaatje. Netto telt alleen het eindresultaat:
  `sw-live.js` is in Node weer weg en heeft hier niets nodig. Toets:
  `tests/live_events.rs`; parity: de revisions-gevallen en een speler-item in
  "Berichten en desktopdashboard".
- **Een mixtape is weer een cassette (shaer-ngix, 744a80ef).** De tracklijst
  is tekst zonder knoppen en het label toont alleen tekst, zoals Rust al
  deed; het bewuste verschil "Cassettelabel" vervalt dus. `embed-cases.json`
  is opnieuw gegenereerd en `tests/embed.rs` vergelijkt weer zonder
  uitzondering.
- **Het chat-template van Berichten.** `pages/messages` sluit sinds de vorige
  ronde `partials/chat-style` in, maar dat template bestond niet: `/messages`
  en het dashboard gaven een 500. Het heeft nu een (lege) tabel en is
  gegenereerd. Wat er in "Berichten en desktopdashboard" daarna nog verschilt
  (`refreshStaleDisplays` die in Node de naam van een lokale acteur invult en
  zo de revisietellers ophoogt, en opmaak in de chat) hoort niet bij deze
  ronde.

### Bijgehaald vanaf `main`: privacy, instelcode, koppelknop en video (port-a)

- **Metadata uit uploads (shaer-5la3, `1a489d1d`).** `media/src/media_privacy.rs`
  is `MediaPrivacy.js`: JPEG, PNG en WebP verliezen EXIF, XMP, tekst en tijd en
  houden kleurprofiel en stand. GIF gaat ongewijzigd door. Audio en video gaan door
  ffmpeg met dezelfde argumenten (`-map_metadata -1`, `+bitexact`, `+faststart`),
  en alleen de titels uit het algemene deel blijven. Elke plek die een upload onder
  `/media` zet, stript eerst: postafbeelding, antwoordmedia, C2S-upload, avatar,
  profielfoto, gemeenschapsbeeld, audiohoes, playlisthoes, archief-import en
  migratie. Wat niet te lezen is wordt niet bewaard; de route antwoordt met 422 en
  de Engelse zin van Node. Voor zeven gemaakte beelden en twee ffmpeg-bestanden
  zijn de bytes van Rust en Node gelijk. Het script `strip-media-places.mjs` voor
  bestaande bestanden blijft Node.
- **Instelcode (shaer-jrnb, `265e37e8` en `756a048e`).** `core/src/setup_code.rs`
  schrijft en leest `.setup-code` naast de database, zoals Node: dezelfde plek,
  twaalf tekens uit Crockford-base32 met regelovergang, modus 0600. Daardoor
  werken `scripts/klonkt-setup-link.sh` en `install.sh` voor beide servers.
  `KLONKT_SETUP_CODE` van minstens acht tekens wint. Bij het opstarten zonder
  account drukt de server de instellink af; met een account ruimt hij het bestand
  op. Het eerste account vraagt de code (403 zonder of met een verkeerde), en het
  bestand gaat weg zodra de gebruiker bestaat. De toetsen geven de code mee via
  `common::config`.
- **Campagne koppelen met een knop (shaer-bfa8, `10909375`).** `/admin/paid`
  vraagt alleen nog client id en secret. `/admin/paid/connect` stuurt een god naar
  Patreon met een getekende state (`purpose: owner`, een uur geldig). De terugweg
  is dezelfde `/paid/callback` als voor patrons. Alleen de god die begon komt
  verder; de rest krijgt 403. Token, campagne en eventueel de pagina worden pas
  bewaard als alles lukte (`paid::exchange_owner_code` en
  `paid::store_owner_connect`). Een andere client id vergeet het token van de
  vorige.
- **Eigen video in een post (shaer-3y5a.1, `91529ff0`).** De webeditor stuurt een
  video in stukken van 8 MiB naar `/posts/video-upload` (`site-web/src/routes/video_upload.rs`):
  POST vraagt ruimte, PATCH voegt toe vanaf `Upload-Offset` en gaat na een
  afgebroken verbinding verder, GET geeft de stand, DELETE breekt af. De grenzen
  zijn die van Node: `VIDEO_MAX_MB` (2048) per video, `VIDEO_SITE_MB` (5120) per
  site, en 1 GiB plus twee keer wat nog binnenkomt vrij op de schijf.
  `core/src/video_converter.rs` is `VideoConverter.js`: één ffmpeg tegelijk, met
  lage prioriteit, met dezelfde argumenten (H.264 in 1080p, SDR, AAC, `+faststart`,
  zonder metadata). Wat al goed is wordt alleen opnieuw verpakt. Een post met een
  video die nog niet klaar is, staat ingepland tot de video klaar is
  (`scheduler::flip_scheduled_posts`, uit daemon naar core verhuisd). Mislukt de
  video, dan wordt de post een concept. Na een herstart gaat de wachtrij verder.
  De bestanden staan in `VIDEO_PATH`, standaard `video/` naast de mediamap, en
  `/media/video/<id>.mp4` serveert ze met de toegang van Node. Een open video
  krijgt een jaar cache en CORP cross-origin. In een betaalde post heeft hij een
  kaartje van 12 tot 24 uur nodig, en de rest krijgt 403. De note krijgt de video
  als bijlage met poster, duur en maat. Ook het archief, `/admin/media/videos` en
  het vertrek uit PAP nemen hem mee. `storage::videos` houdt per database bij waar
  de video's staan, zodat `buildNote` met alleen een `Connection` ze vindt; de
  aanroepen in federation hoefden niet te veranderen. Het Rust-eigen AV1-werk
  (`06f04f59`) blijft zoals het was. Het geldt voor uploads onder `/media` en komt
  `/media/video` niet tegen, want dat pad wordt eerder afgehandeld. Net als bij
  MediaPrivacy valt Rust terug op `ffmpeg` uit `PATH` als `ffmpeg-static`
  ontbreekt. Node geeft `renderVideos` `res.locals.lang` mee, maar zet die nergens.
  Het wachtbericht is daardoor altijd Nederlands, en Rust volgt dat. Het schema
  kreeg `videos` en ook `account_app_use`, de buurtabel uit `database.js`. Die
  laatste staat nu ook in de gebruikerstabellen van het PAP-vertrek, zoals in Node.
  `normalize_path` negeert hoofdletters in `/posts/video-upload`, zoals Express.

### Volgorde van de volgende stappen

Een voorstel, nog niet vastgesteld:

2. **De rest van ActivityPub-lezen**: actor, followers en following (deel 1,
   klaar); notes, replies en featured (deel 2, ronde 1, klaar); de outbox
   (ronde 2, klaar); de muziekcollecties en de content negotiation op de
   menselijke URL's (ronde 3, klaar).
3. **Sessies en login**: de ondertekende `pcms.sid`-cookie en de
   `sessions`-tabel lezen en schrijven, de Origin-controle tegen CSRF, de
   kijkerpoort, in- en uitloggen (ronde 1, klaar); het eerste account, het
   wachtwoord herstellen, aanmelden in PAP en `?owt=` (ronde 2, klaar).
4. **De shell in minijinja**: de render-pijplijn van `middleware/render.js`
   (htmx-fragment of hele pagina, i18n, thema, nonce in elke `<script>`), de
   404 en de inlogpagina's (ronde 1, klaar); de pagina's met een kop, home,
   een post, het archief, de bel en de wardpoort (ronde 2, klaar); de andere
   openbare pagina's (ronde 3, klaar); feeds, sitemap, manifest, favicon, sw.js,
   robots.txt, /assets, /media, /themes en de og-afbeelding (ronde 4, klaar).
5. **Federatie schrijven**: transport, HTTP-signatures, key-cache en
   ondertekend AP-lezen (ronde 1, klaar); OpenWebAuth en uitgaande bezorging
   met wachtrij en backoff (ronde 2, klaar); de binnenkomende S2S-inbox,
   guardianship, peilingen en kaarten (ronde 3, klaar); uitgaande AP-acties,
   migratie, blokkades en `/follow`, `/door`, `/migration`, `/moves` (ronde 4,
   klaar); OAuth 2.0 en alle C2S-eindpunten (ronde 5, klaar).
6. **Beheer en dashboard**: thumbnails, LiveSocket `/ws/views` en het
   Guardian PWA (ronde 1, klaar); `/account/*`, `/account/actor/*`,
   `/account/delete*`, `/account/download/*` en PAP `/admin/*` (ronde 2, klaar);
   `/admin` (basis, gebruikers, sites, instellingen, SEO, stats, updates,
   Patreon/paid, EPK, nieuwsbrief, shows) en `/push/*` (ronde 3, klaar);
   `/admin/media/*`, `/admin/migrate/*`, `/admin/audio/*`, `/admin/playlists/*`,
   `/admin/listeners`, `/audio/*`, `/paid/*` en post-CRUD `/posts/*` (ronde 4,
   klaar: `cargo test` 357/357, `parity.mjs` 1815/1815 gelijk en 35 bewust
   anders, 12 nieuwe templates en `passkey.rs` voor ES256/EdDSA/RS256);
   Krant/Connect/Messages/blocks/activity-log/authorize-interaction en previews:
   redirects, `/blocking/*`, `/boosts/*`, `/authorize_interaction/*`,
   `/posts/:slug/fedi-*`, `/interactions/*`, `/fediverse/*`,
   `/followers/:id/remove`, `/connect/{approve-followers,add-to-hub}`,
   `/hub/{status,join,leave}`, `/sent-follow-requests/retract` en
   `/follow-requests/:decision` (ronde 5a, klaar: `ronde5a` 3/3, `parity.mjs`
   1834/1834 gelijk en 35 bewust anders, 7 templates en `frame-src 'self'`
   aanscherping op `/authorize_interaction`);
   `/connect`, `/news`, `/news/follow`, `/news/unfollow`, `/news/autoboost`,
   `/news/like`, `/news/boost`, `/news/vote`, `/news/following.csv`,
   `/news/following/import` en `/news/media` (ronde 5b, klaar: `ronde5b` 3/3,
   `parity.mjs` 1848/1848 gelijk en 35 bewust anders, 13 templates plus
   `list_connections`, `vote_on_poll`, `availability_statuses_for` en
   `connectDisplay`);
   `/news/preview`, `/news/preview/revisions`, `/messages`, `/messages/read`,
   `/messages/guardianship`, `/messages/quick-reply` en `/messages/reply`
   (ronde 5c, klaar: `ronde5c` 3/3, alle 15 nieuwe parity-cases plus db-check
   gelijk; totaal `parity.mjs` 1862/1864 gelijk en 35 bewust anders, 2
   tijd/tie-break-flakes buiten 5c; 9 nieuwe templates plus `note-body.html`
   witruimtefix, `media_parts` niet-string `type`-fix, `messages.rs` en
   `ap_pending_follows`-fix in `fedi.rs`);
   `/hub`, `/hub/audio`, `/hub/recent`, `/hub/played` en `hub-desktop` (ronde
   5d, klaar: `ronde5d` 2/2, alle 11 nieuwe parity-cases plus db-check gelijk;
   ronde 5a-5d gericht `61/61 gelijk` na `msg-item.py` `|stringify`-fix voor
   `data-edit-mentions` escaping; 6 nieuwe templates plus `hub_catalog.rs`).
   Stap 6 is hiermee afgerond.
7. **Achtergrondwerk** (klaar): scheduler (`flip_scheduled_posts`,
   `close_expired_polls`), delivery-worker, door-watch, wake-watch (`absence`)
   en PAP-departures in `rust/src/background.rs`, gestart vanuit `main.rs`
   (over te slaan met `KLONKT_NO_BG=1` voor `parity.mjs`). `stap7` 2/2.
8. **Het schema naar Rust** (klaar): `rust/src/schema.rs` bevat `001-init.sql`
   plus alle idempotente tabellen, `ensure_column`-migraties, indexen,
   `feed_state_triggers` en `live_revisions`-triggers (inclusief PAP-variant).
   `Db::open_or_init` maakt de map en een lege database automatisch aan.
   Opstartmigraties `migrate_reactions`, `migrate_hashtag_tags` en
   `ensure_primary_site` draaien bij het starten in `main.rs`. `stap8` 3/3:
   tabellen, kolommen, indexen en triggers komen exact overeen met Node's
   `rust/tests/fixtures/schema.sql`.
   Totaal na stap 8: `cargo test -j 1` 373/373 over 40 suites (0
   waarschuwingen); `cargo build --release -j 1` schoon (53M binary);
   `parity.mjs` tegen de release-binary `1873/1876 gelijk` en `35 bewust
   anders` (de 3 overgebleven diffs zijn timing-races: lokale `gated_setting`-
   bezorging in `ap_guardian_events` waar Rust sneller is dan Node, plus de
   bekende `refreshStaleDisplaysSoon`-race op `geschorst` in ronde 5c).
9. **De big bang**: klaar voor cutover-proefdraai; nog niet live uitgerold of
   gepusht. Per instance pm2 of systemd van Node naar de release-binary
   overschakelen gebeurt alleen na expliciete toestemming met naam van de
   instance.
