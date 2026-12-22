# Overdracht: de Rust-herschrijving van Klonkt

Voor de AI of de mens die het werk overneemt. Bijgewerkt op 10-12-2026, bij
commit f48b794 op `wip/rust-rewrite`. Het hoofddocument is
[rust-rewrite.md](rust-rewrite.md): het besluit, de spelregels, de indeling
van `rust/` en de stand per stap. Dit stuk zegt waar je begint, aan welke
regels je je houdt, en wat er nu ligt.

## Eerst lezen

1. [rust-rewrite.md](rust-rewrite.md): "Spelregels voor elke overgezette
   route", "Indeling van `rust/`" en "Stand". Ga niet verder zonder die drie.
2. `CLAUDE.md` in de wortel van de repo: de huisregels.
3. De epic **shaer-zltl** in beads (`bd show shaer-zltl`, vanuit
   `~/work/shaer-frontend`): de notities per ronde.

## Waar alles staat

| Wat | Waar |
|---|---|
| Branch | `wip/rust-rewrite` |
| Worktree op Robins machine | `/home/robo/work/klonkt-rust` (de Rust-code in `rust/`) |
| Gedeelde checkout, **niet aanraken** | `~/work/klonkt` staat op `feature/messages-chat`, met niet-gecommitte wijzigingen van Robin (o.a. `src/assets/css/fediverse-dashboard.css`). Niet committen, niet weggooien, geen branch wisselen, geen stash of reset. |
| Issues | `~/work/shaer-frontend/.beads`: `bd` altijd vanuit `~/work/shaer-frontend`, nooit in deze repo. `.beads/interactions.jsonl` daar niet committen. |
| Pushen | `git@github.com:roboburr/klonkt.git` en `klonkt-vps:git-repos/prutfolio.git`, met de ssh-URL's (de https-origin faalt). De lokale remote `prutfolio` niet veranderen. Controleer daarna met `git ls-remote` op beide. |

## Release-eis: meerdere Klonkts op één VPS

Robin wil een instance afzonderlijk kunnen bijwerken en andere instances op
hun huidige versie laten draaien. Dit moet in de updater en installer zijn
afgerond en getest voordat Rust de standaardserver van `main` of `stable`
wordt.

- Eén gedeelde, lokale broncodebuild per revisie en toolchain. Gebruik één
  serverbrede buildlock (`flock` via `rust/tools/build-release.sh`), één
  Cargo-buildjob en hergebruik de buildcache. Bij meerdere bouwgebruikers
  moet dezelfde `KLONKT_BUILD_LOCK` worden ingesteld.
- Bewaar elke gebouwde revisie in een eigen releasemap met een bijpassende
  binary én runtimebestanden (templates, assets, vertalingen, platforms en
  service worker). Instances met dezelfde versie mogen die release delen.
- Iedere instance houdt een eigen actieve releaseverwijzing, `.env`, poort,
  database en media-/audio-opslag. Een update kan één gekozen instance of
  meerdere gekozen instances omschakelen. Andere instances houden hun
  oude release. Herstart gekozen instances achter elkaar.
- Bouw en controleer de nieuwe release voordat de verwijzing van een
  instance wordt omgezet. Houd de vorige release beschikbaar voor rollback.
  Ruim een oude release pas op als geen instance die gebruikt.
- Sluit dit aan op de bestaande split-layout in `deploy/MULTI-INSTANCE.md`,
  `scripts/install.sh`, `scripts/klonkt-refresh-updater.sh` en
  `deploy/klonkt@.service`. De huidige Node-installer en Node-updater moeten
  hun werking behouden zolang die installaties ondersteund worden.
- Verifieer in de bestaande updater-tests een update van één instance naast
  een instance die op een vorige versie blijft, twee gelijktijdige updates,
  hergebruik van dezelfde broncodebuild, een mislukte build en een rollback.
  Test de afzonderlijke instances met hun eigen data en de juiste runtimebestanden.

De dev-updater gebruikt `rust/tools/dev-update/` en een systemd-luistersocket
per instance. De build en proef lopen terwijl de vorige release bereikbaar
blijft. Houd de luistersocket actief bij de serviceherstart, zodat nieuwe
verbindingen tijdens de overdracht kunnen wachten. Verifieer dit voor de
algemene multi-instance-updater, inclusief ActivityPub-bezorging en rollback.
Voor eigen AV1-video-uploads is een vergelijkbare hostlock beschikbaar via
`KLONKT_VIDEO_ENCODE_LOCK`. Zie [de Rust-README](../rust/README.md).

## Regels die Robin gaf

- **Niet uitrollen** naar de servers zonder zijn uitdrukkelijke toestemming.
  Node blijft de server tot de big bang.
- **Privacy bij externe media.** Hub- en Fediverse-audio/video gaat via de
  eigen Klonkt-mediaproxy, zodat de mediaserver niet het IP-adres van de
  bezoeker krijgt. Stream de body met backpressure en begrens de omvang,
  ook bij een antwoord zonder Content-Length.
- **Een bug in Node repareer je alleen in Rust.** Node-code blijft
  onveranderd. Zo'n verschil krijgt in `rust/tools/parity.mjs` een
  `bewust: '... (shaer-xxxx)'`, een alinea onder "In Rust gerepareerd, in
  Node nog niet" in rust-rewrite.md, en een issue voor de Node-kant in
  shaer-frontend (`bd create ... --type=bug`).
- **Repareren mag direct**, zonder eerst te vragen ("je mag meteen fixes
  doorvoeren").
- **Commentaar en commitberichten in het Nederlands**; identifiers,
  URL-paden en CSS-klassen in het Engels. Commits eindigen met
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` (of de regel
  van het model dat je bent).
- **Commit alleen je eigen bestanden.** Niet mergen naar main, niet
  deployen.
- **Werk per ronde, met akkoord.** Robin geeft per ronde akkoord ("Ja,
  ronde 3"). Begin geen nieuwe stap zonder dat.
- **Antwoorden in het Nederlands**, kort, met wat er gedaan is en wat nog
  niet.
- **Stop bij 96% weekverbruik** van het Claude-abonnement. Kijk tussendoor
  naar het verbruik.
- **De machine heeft 6 GB geheugen en `/tmp` is tmpfs.** Nooit drie
  cargo-builds tegelijk. Een subagent bouwt met
  `CARGO_TARGET_DIR=/home/robo/.cache/klonkt-targets/<naam> CARGO_BUILD_JOBS=1`
  in een eigen kopie; jij intussen met `CARGO_BUILD_JOBS=2`. Draai parity
  niet terwijl een `cargo test` `target/debug/klonkt` opnieuw linkt.

## Hoe je werkt

Een route overzetten gaat steeds zo:

1. Lees de Node-route en alles wat hij aanroept. Kopieer de SQL letterlijk,
   met de helpers uit `access.rs` (`openbaar_sql`, `niet_direct_sql`).
2. Schrijf de Rust-route en hang hem waar Node hem hing. De volgorde van
   `server.js` telt: zie `app.rs` en `routes/pages.rs` (`fallback`,
   `page_reply`, `site_page`).
3. Een EJS-view zet je om met `rust/tools/ejs2jinja.py`. Per view is er een
   tabel in `rust/tools/ejs2jinja/{pages,partials}/<view>.py` (RENAME, MAP,
   SKIP_TAGS, SUFFIX, PREFIX). `--check` kijkt of de templates nog kloppen.
4. Voeg gevallen toe aan `rust/tools/parity.mjs`. Een profiel heeft `extra`
   (seed), `env`, `headers` en `cases`; een geval kan `bewust`, `koek`,
   `bewaar`, `statusOnly` en `hangt` hebben. Draai vanuit de worktree, na
   `cargo build`:
   `TZ=UTC PARITY_ALLEEN="<deel van de profielnaam>" node rust/tools/parity.mjs`.
5. Schrijf Rust-toetsen in `rust/tests/<onderwerp>.rs` (de helper staat in
   `tests/common/mod.rs`) en unit-tests in de module zelf.
6. Werk rust-rewrite.md bij: de moduletabel, de sectie van de ronde, de
   bewuste verschillen.

Wat JavaScript-gedrag nadoet, staat in `js.rs` (UTF-16-slices, `parseInt`,
`Date.parse`, `toISOString`, `v8_sort`, `encodeURIComponent`). Express' `send`
en ETag staan in `http/reply.rs`, rijen zoals better-sqlite3 ze gaf in
`row.rs`. Hergebruik die helpers; schrijf ze niet opnieuw.

### De controles voor een commit (allemaal groen)

```bash
cd rust && cargo build    # geen waarschuwingen
```

```bash
cd rust && cargo test --no-fail-fast
```

```bash
TZ=UTC node rust/tools/parity.mjs
```

```bash
npm test
```

```bash
python3 rust/tools/ejs2jinja.py --check
```

```bash
node rust/tools/dump-mime-types.mjs --check
```

`npm test` hoeft alleen als er iets aan de Node-kant of de seeds verandert;
de Node-code zelf verander je niet. De stand bij f48b794:

| Controle | Uitkomst |
|---|---|
| parity (UTC) | 1542/1542 gelijk, 35 bewust anders |
| Rust-tests | 293 geslaagd |
| npm test | 1673/1673 |

## Valkuilen die al een keer bijten

- **`http::normalize_path` haalt de slash aan het eind weg** voordat een
  route het pad ziet; het oorspronkelijke pad staat in de extensie
  `OriginalUri`. De statische bestanden hebben dat nodig (`/assets/` is niet
  `/assets`).
- **Een router die in Express onder een pad hing** (`/search`, `/tag`,
  `/type`, `/users`, `/auth`) gaf `req.path` relatief. Rust geeft het hele
  pad. Parity trekt dat gelijk (canonical, `?r=`, robots, het tabje onderaan);
  zie shaer-coq7.
- **Een tijd uit de database zonder zone leest Rust als UTC**, Node als
  lokale tijd. Parity draait beide servers daarom in UTC; het verschil leggen
  de Rust-toetsen vast.
- **Een 500 in ontwikkelmodus** heeft in Node de stack in de body. Vergelijk
  dan met `statusOnly`.
- **`updated_at` en `created_at` krijgen bij invoegen de tijd van nu.** Zet
  ze in een seed of toets expliciet.
- **Een tekst die geen datum is** ('geen datum') sorteert in een DESC op
  `published_at` boven alle datums.
- **`.length` binnen een `t()`-argument** zet ejs2jinja niet om: daar is
  een MAP-regel voor nodig.

## Wat er nu ligt

Klaar: stap 1 (fundament), 2 (ActivityPub lezen), 3 (sessies en login) en
stap 4 (de shell en alle openbare pagina's, feeds, het manifest, de favicon,
`sw.js`, `/assets`, `/media` en `/themes`), op één ding na.

### De volgende taak: de og-kaart (stap 4, ronde 4, het laatste stuk)

Robin besloot dit op te pakken **na de reset van het weekverbruik op
14-12-2026, 03:00 UTC**.

`GET /og/:slug.png` (`src/routes/og.js`, `src/services/OgImageService.js`)
is een PNG van 1200×630 met de kleuren van de site. Node rendert hem met
`@resvg/resvg-js` 2.6.2 en het font `src/assets/fonts/fraunces-og.ttf`.

- **Plaats:** in Node hangt de route voor `resolveSite` en voor de poorten.
  In Rust dus bovenaan `page_reply` (of in `fallback`), alleen buiten PAP.
  Het pad matcht zonder op hoofdletters te letten: `/:slug.png`.
- **Eerst de cache van Node lezen.** Node bewaart elke kaart in
  `<map van DATABASE_PATH>/og/<sleutel>.png`. De sleutel is de eerste 16
  hextekens van de sha1 over
  `[TEMPLATE_VERSION=1, slug, palette, accent, theme, title || '', tagline || description || ''].join('\x1f')`.
  Staat de kaart er, stuur dan die bytes: dan is het antwoord gelijk aan
  dat van Node.
- **Alleen tekenen wat ontbreekt**, met de crate `resvg` (met `usvg` en
  `fontdb`), en hetzelfde font zonder systeemfonts. Bouw de SVG letterlijk
  na uit `buildSvg`. De kleuren (`paper`, `ink`, `accent` per palet en
  thema) staan in `ThemeService.PALETTES`; Rust kent de paletnamen wel, maar
  die kleuren nog niet, dus neem ze over. Schrijf het resultaat in dezelfde
  cache.
  Byte-voor-byte gelijk met resvg-js is niet waarschijnlijk. Vergelijk in
  parity een vers getekende kaart daarom op status en headers
  (`statusOnly`), en een kaart uit de cache byte voor byte.
- **Headers:** `Content-Type: image/png` en
  `Cache-Control: public, max-age=86400`. Een onbekende site of een mislukte
  render geeft `res.status(404).end()`.
- **Geheugen:** resvg is een flinke afhankelijkheid. Bouw met
  `CARGO_BUILD_JOBS=2`.

### Daarna: stap 5, federatie schrijven

HTTP-signatures, de inbox, bezorging met backoff en de tijdlijn
(`ap-inbox.js`, `ap-timeline.js`, `ActivityPubService.js`). Knip het in
rondes zoals stap 2 tot en met 4, en vraag Robin per ronde om akkoord.
Toets tegen een nep-server in parity; stuur **nooit** iets naar een echte
server. Ook in stap 5: in de zoekbalk een geplakt adres of
`@naam@server` ophalen, de herkeuring van oude Cirkel-rijen (shaer-7jkp),
en `maybeCrawlThread`.

### Losse eindjes (staan ook in rust-rewrite.md)

- **Downloads en statische bestanden:** Rust streamt lokale media en de
  externe audio-/videoproxy met backpressure en ondersteunt bytebereiken.
- **Verkleinen** (`/media/thumb`, `/img/a`): Rust stuurt altijd naar het
  origineel. Dat hoort bij stap 6, media.
- **`OPTIONS` op een pad van één segment zonder route:** Node geeft 200,
  Rust 404.
- **Een afzender zonder `@`** (`smtp_from` leeg) laat lettre weigeren, waar
  nodemailer de mail stuurde.
- **Bij een 412 of 416 op een statisch bestand** hingen in Node de headers
  van send nog aan de 404 erna; in Rust niet.

### Node-issues die op deze branch zijn ontstaan

In shaer-frontend:

| Issue | Wat |
|---|---|
| shaer-coq7 | `req.path` onder een router |
| shaer-bxby | een null in `media_json` legt de Cirkel plat |
| shaer-ti9c | XSS op `/embed` |
| shaer-hu66 | een verzoek blijft hangen bij een e-mailveld dat geen tekst is |
| shaer-5jer | een kapotte `profile_links`, ook op `/links` |
| shaer-gbyz, shaer-o4xw, shaer-r4ib | eerdere stappen; zie rust-rewrite.md |

Ze blijven open tot iemand Node repareert. Daarna haal je het
`bewust`-geval in parity weg.
