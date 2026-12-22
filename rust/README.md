# Klonkt in Rust

> **Alpha.** Node (`npm start`) blijft de productie-entrypoint. De
> Rust-server bevat de publieke site, federatie inclusief de inbox en
> bezorging, authenticatie, beheer en achtergrondtaken. De stand en nog
> openstaande punten staan in [docs/rust-rewrite.md](../docs/rust-rewrite.md).
> Uitrollen alleen met uitdrukkelijke toestemming van Robin. Wie het werk
> overneemt, begint bij [de overdracht](../docs/rust-rewrite-handover.md).

De big-bang-herschrijving van de Node-server. Aanpak, stand en volgorde:
[docs/rust-rewrite.md](../docs/rust-rewrite.md).

Bij de vormgeving van Rust gebruiken we geen eenzijdige linker accentstrepen
op kaarten, citaten, meldingen of geselecteerde rijen. Gebruik een rustige
achtergrond of een gelijkmatige rand rondom. Functionele scheidingslijnen in
een lay-out en tussen knopsegmenten blijven behouden. De Rust-specifieke
kaartopmaak staat in `src/assets/css/rust-design.css`.

Vanuit de wortel van de repo:

```bash
cargo test --workspace --manifest-path rust/Cargo.toml
```

```bash
cargo build --manifest-path rust/Cargo.toml && node rust/tools/parity.mjs
```

## Workspace en bouwen op een kleine VPS

De Rust-server is één executable, opgebouwd uit lokale crates. Iedere crate
heeft een `Cargo.toml` en een eigen `src/`. Cargo bewaart de resultaten van een
build in `rust/target/`; bewaar die map tussen updates. Een wijziging in een
crate leidt tot hercompilatie van die crate en de crates die ervan afhangen.

- `foundation`, `config`, `identity`, `text`, `storage` en `http` bieden de
  basisfuncties, identiteit, tekst, database en HTTP-primitieven.
- `presentation`, `content`, `federation`, `media` en `social` bevatten
  de domeindiensten. `ap-model`, `ap-transport` en `ap-timeline` bevatten
  de zelfstandige ActivityPub-onderdelen. `federation` bevat de gekoppelde
  publicatie-, bezorging- en inboxdiensten met een eigen `FederationState`.
- `core` verzorgt gedeelde applicatiestatus en helpers. `daemon` bevat
  de achtergrondtaken.
- De `*-web`-crates bevatten de HTTP-routes en hun routerregistratie per
  functie. De hoofdcrate stelt de routers samen en start de server.

Voor een broncodebuild met één compileertaak tegelijk, vanuit de repo:

```bash
cargo build --manifest-path rust/Cargo.toml --release --locked -j 1
```

Op Linux met een geschikte `lld`-linker (bijvoorbeeld het pakket `lld`)
kan ook de laatste linkstap met één thread draaien:

```bash
cargo rustc --manifest-path rust/Cargo.toml --release --locked -j 1 \
  --bin klonkt -- -C link-arg=-fuse-ld=lld -C link-arg=-Wl,--threads=1
```

Gebruik bij volgende updates dezelfde buildopdracht, zodat Cargo het werk
uit de vorige build kan hergebruiken. In een lokale cgroup-proef met een
gevulde Cargo-cache bouwden een wijziging in `daemon` en een wijziging in
`admin-web` binnen een limiet van 384 MiB zonder swap (8 en 9 seconden).
Een grotere wijziging in `federation`, die afhankelijke crates opnieuw
compileerde, duurde 42 seconden onder een limiet van 512 MiB en benutte
maximaal 74 MiB swap.
De limiet gold voor de buildprocessen; het OS en daarin reeds geladen
bestanden tellen anders mee dan bij een volledig koude, kleine VPS.

De releaseprofielen van de eigen crates zijn ingesteld op weinig
compilergeheugen (`opt-level = 0`, `codegen-units = 64`). Externe
bibliotheken behouden hun release-optimalisatie. Dit is een proefprofiel
met een afweging tussen RAM bij het compileren en snelheid tijdens gebruik.
De crates waar elke pagina doorheen gaat (`core`, `social-web`, `social`,
`storage`, `ap-timeline`, `content`, `presentation`, `foundation`, `text`)
staan op `opt-level = 1`. Op een kopie van de dev-database ging het
dashboard daarmee van 35 naar 23 ms serverwerk; de build kost per crate 2
tot 4% meer geheugen en ongeveer 35% meer CPU-tijd. De zwaarste crate bij
het bouwen blijft `federation`, op `opt-level = 0`.
Een grote wijziging in gedeelde code of een eerste installatie kan meer
geheugen kosten dan een update van een afzonderlijke routecrate.

## Meerdere instances op één VPS

Gebruik voor broncode-updates van alle Rust-instances op dezelfde
Linux-server het buildscript. Het gebruikt `flock` om builds van dezelfde
servergebruiker achter elkaar uit te voeren, met één Cargo-buildjob per keer.

```bash
rust/tools/build-release.sh
# Met de geheugenarme linkstap op Linux met lld:
rust/tools/build-release.sh --lld
```

De standaardlock is `${XDG_CACHE_HOME:-$HOME/.cache}/klonkt/rust-build.lock`.
Als de instances verschillende systeemgebruikers hebben, wijs dan met
`KLONKT_BUILD_LOCK` voor alle buildprocessen hetzelfde toegankelijke
lockbestand aan. Bewaar dit bestand tussen updates.

Bij dezelfde broncoderevisie en toolchain kan de VPS één build maken en de
plaatselijk gebouwde executable voor de instances op die versie hergebruiken.
Een instance moet zijn eigen versie kunnen kiezen. Bewaar daarom per
bronrevisie een aparte releasemap met de bijbehorende binary, templates,
assets en Rust-runtimebestanden. Iedere instance behoudt zijn eigen actieve
releaseverwijzing, configuratie, database en mediaopslag. Zo kan één instance
worden bijgewerkt terwijl een andere zijn eerdere versie blijft gebruiken.
De gedeelde buildlock geldt ook voor gelijktijdige updates naar verschillende
revisies.

Voordat Rust de standaardserver op `main` of `stable` wordt, moeten de
bestaande installer, `klonkt-update` en de systemd-multi-instance-template
op deze releasekeuze worden aangesloten en getest. De huidige Node-updater
kan de Rust-server nog niet bijwerken. Zie ook de release-eisen in
[de overdracht](../docs/rust-rewrite-handover.md) en
[de multi-instance-installatie](../deploy/MULTI-INSTANCE.md).

## Dev-updater en overdracht

Op `dev.klonkt.com` bouwt de updater de gekozen revisie uit broncode in een
eigen releasemap. De compileercheckout houdt een vast bronpad en behoudt de
Cargo-cache, zodat opeenvolgende builds ongewijzigde crates kunnen hergebruiken.
Beheer → Updates toont de fase en een geschatte resterende
tijd op basis van eerdere updates. De actieve release blijft tijdens de build
en de geïsoleerde proef bereikbaar. Bij een mislukte omschakeling wordt de
vorige systemd-service teruggezet. De dev-updater in `tools/dev-update/` is
specifiek voor deze instance.

De Rust-server ondersteunt op Linux één door systemd geactiveerde TCP-socket.
Bij een volgende dev-update behoudt `klonkt-dev-rust.socket` de luisterpoort;
nieuwe verbindingen wachten in de socket terwijl de oude server zijn lopende
verzoeken afsluit en de nieuwe server start. De wachtrij is begrensd. Tijdens
de herstart worden federatieverzoeken tijdelijk gebufferd op TCP-niveau en
kunnen externe servers na een time-out een bezorging opnieuw proberen. Een
afzonderlijk blijvend federatieproces is nog geen onderdeel van deze updater.
Elke instance behoudt zijn eigen luisterpoort en actieve release.

## Lokale video-uploads

Rust kan voor nieuwe eigen video-uploads een kleinere AV1/MP4-variant maken.
Op Linux is daarvoor FFmpeg met `libsvtav1` en AAC nodig. Het origineel is
onmiddellijk beschikbaar en blijft bewaard. Een kleine wachtrij op schijf en
een hostlock zorgen ervoor dat één encoder per systeemgebruiker draait. Geef
bij meerdere systeemgebruikers dezelfde toegankelijke `KLONKT_VIDEO_ENCODE_LOCK`
op. De encoder gebruikt één CPU, maximaal 720p, een doelbitrate van 900 kbit/s
voor beeld en 128 kbit/s voor geluid. Een variant wordt alleen gepubliceerd
als die kleiner is dan het origineel.

AV1-geschikte browsers krijgen via het normale `/media/`-pad met `?av1=1`
de afgeleide als die klaar is, onder dezelfde toegangscontrole. Andere
browsers gebruiken het origineel. De interne `.klonkt-av1`-map is privé en
moet bij een externe bestandsserver eveneens afgeschermd blijven. Externe
Hub- en Fediverse-media blijven via de lokale streamingproxy lopen.

`cargo test --workspace` voert ook de unit-tests van de deelcrates uit.
Gebruik bijvoorbeeld `cargo test -p klonkt-storage --manifest-path
rust/Cargo.toml` om één crate te testen.
