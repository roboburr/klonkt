# Overdracht: de Rust-herschrijving van Klonkt

Voor de AI of de mens die het werk overneemt. Bijgewerkt op 23-12-2026, na
de merge van `main` tot `98f95586` (release 2.1.1) in `wip/rust-rewrite`. Het hoofddocument is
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
  `bewust: '... (shaer-xxxx)'`, een alinea onder de bewuste verschillen in
  rust-rewrite.md, en een issue voor de Node-kant in shaer-frontend
  (`bd create ... --type=bug`). Neemt Node de reparatie over, dan gaat de
  markering weg (zo gebeurde in `429c99ed` met alle zeven van toen).
- **Wat Node erbij krijgt, haal je bij.** Merge `main` in deze branch en zet
  over wat Node nieuw doet; zie "Bijgehaald vanaf `main`" in rust-rewrite.md.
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
de Node-code zelf verander je niet. `npm test` heeft een eigen `npm ci` in de
worktree nodig: de `node_modules` van de gedeelde checkout is voor een oudere
Node gebouwd (better-sqlite3 laadt niet onder v24). De stand op 23-12-2026:

| Controle | Uitkomst |
|---|---|
| parity (UTC) | 2001/2001 gelijk, 0 bewust anders |
| Rust-tests (`--workspace`) | 431 geslaagd |
| npm test | 1906/1906 |

## Valkuilen die al een keer bijten

- **`http::normalize_path` haalt de slash aan het eind weg** voordat een
  route het pad ziet; het oorspronkelijke pad staat in de extensie
  `OriginalUri`. De statische bestanden hebben dat nodig (`/assets/` is niet
  `/assets`).
- **Een tijd uit de database zonder zone is UTC**, in beide sinds
  `429c99ed` (`dbDate`). Parity draait toch met `TZ=UTC`: tijden van buiten
  volgen de regel van V8.
- **Een nieuwe Node-view krijgt pas een template als hij een tabel heeft** in
  `rust/tools/ejs2jinja/`. Zonder tabel slaat `ejs2jinja.py` hem over en
  geeft de pagina een 500 (zo ging het met `partials/chat-style`).
- **De schijf loopt vol.** Een target-map van een subagent wordt al snel
  40 GB. Gooi hem weg zodra zijn branch gemerged is, en ruim
  `rust/target/debug/incremental` op als het krap wordt.
- **Een 500 in ontwikkelmodus** heeft in Node de stack in de body. Vergelijk
  dan met `statusOnly`.
- **`updated_at` en `created_at` krijgen bij invoegen de tijd van nu.** Zet
  ze in een seed of toets expliciet.
- **Een tekst die geen datum is** ('geen datum') sorteert in een DESC op
  `published_at` boven alle datums.
- **`.length` binnen een `t()`-argument** zet ejs2jinja niet om: daar is
  een MAP-regel voor nodig.

## Wat er nu ligt

Stap 1 tot en met 6 zijn overgezet (zie "Stand" en "Volgorde van de volgende
stappen" in rust-rewrite.md), en `main` is bijgehaald tot `98f95586`. Wat Node
daarin erbij kreeg, is overgezet; zie de drie secties "Bijgehaald vanaf
`main`" daar.

Nog Rust-eigen, met akkoord van Robin: het ingeklapte gesprek zonder zijn
gelezen berichten (`45a479ea`). De Node-issues die op deze branch ontstonden
(shaer-coq7, shaer-bxby, shaer-ti9c, shaer-hu66, shaer-5jer, shaer-gbyz,
shaer-o4xw, shaer-r4ib) zijn in Node gerepareerd (`429c99ed` en `cbfd0d39`).

### Losse eindjes (staan ook in rust-rewrite.md)

- **`OPTIONS` op een pad van één segment zonder route:** Node geeft 200,
  Rust 404.
- **Een afzender zonder `@`** (`smtp_from` leeg) laat lettre weigeren, waar
  nodemailer de mail stuurde.
- **Bij een 412 of 416 op een statisch bestand** hingen in Node de headers
  van send nog aan de 404 erna; in Rust niet.
- **`renderVideos` krijgt in Node `res.locals.lang` mee, die niemand zet**: het
  wachtbericht is altijd Nederlands, in Rust ook. Een Node-fout voor Robin.
