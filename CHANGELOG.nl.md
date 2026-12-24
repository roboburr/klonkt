# Wijzigingen — Klonkt

Alle noemenswaardige wijzigingen aan Klonkt. Nieuwste bovenaan.
Versies volgen [SemVer](https://semver.org/lang/nl/) (`1.0.0-beta.N` tijdens de beta).

## [Unreleased]

## [2.2.1] · 2026-12-24

### Toegevoegd
- **Neem je speler mee.** Staat je speler open en volg je vanuit je Cirkel, de Krant of
  'Je volgt' een link naar een andere Klonkt, dan bedienen de afspeel- en wachtrijknoppen
  daar je eigen speler. Dat staat er dan bij, en met 'Hier luisteren' speelt het toch
  daar. De andere site hoort alleen de titel van muziek die je daar startte, en haar
  server komt er niet aan te pas. Het stopt als je je speler sluit.

### Opgelost
- **Van de speler naar de post.** Van een nummer op een album of bandje vindt de speler nu
  ook de post als je het op de voorpagina startte.

## [2.2.0] · 2026-12-24

### Toegevoegd
- **Je speler is een kamer.** Open het spelervenster in één browser en daar komt het
  geluid vandaan. In elke andere browser waar je bent ingelogd, ook op je telefoon,
  bedienen de knoppen dan die speler. 'Hier luisteren' haalt de muziek naar waar jij
  bent, op dezelfde seconde. Alleen je eigen Klonkt geeft de berichten door, en die
  bewaart niet wat je speelt.
- **Een echte wachtrij.** Naast elk nummer, album en bandje staat een knop om het in de
  wachtrij te zetten. Het speelt na het lopende nummer, of als eerste als je dat kiest.
  Je haalt nummers er ook weer uit, en wat je toevoegde blijft staan als je iets anders
  start.
- **De speler onthoudt waar je was.** Sluit je Klonkt en open hem binnen een dag weer:
  hetzelfde nummer staat klaar op dezelfde seconde, en één klik speelt verder.
- **Eén speler over al je vensters.** Staat je Klonkt in meer vensters of tabbladen open,
  dan toont elk wat er speelt en kun je overal pauzeren, overslaan en spoelen. Er
  klinkt er maar één. Sluit je die, dan speelt een ander venster verder.
- **De speler in een eigen venster.** De knop naast het volume opent een klein venster met
  alleen de speler. Wat je op een pagina start speelt dan daar. Sluit je het, dan
  stopt de muziek.
- **Verder luisteren op je eigen Klonkt.** Luister je op de Klonkt van een ander, dan ga je
  op dezelfde seconde verder in je eigen speler. Andere sites kunnen dat ook aanbieden
  met een link, zie `docs/player-handover.md`.

### Opgelost
- **Volgende begon halverwege.** Hield de browser de muziek tegen na het laden van een
  pagina en drukte je op volgende, dan begon dat nummer waar het vorige was gebleven.

## [2.1.4] · 2026-12-24

### Toegevoegd
- **Je app kan een volgverzoek opnieuw versturen.** Apps zoals Shaer zien wanneer elk
  verzoek ging en of het aankwam, en kunnen het nog eens versturen, net als de knop
  op Connect.

## [2.1.3] · 2026-12-24

### Toegevoegd
- **PeerTube-video's in je Nieuws.** Volg een kanaal of account op PeerTube en de
  nieuwe video's staan er, met beeld en lengte, en spelen in de speler van Klonkt.
  De laatste komen meteen mee als je begint te volgen. Je server haalt de video op,
  dus PeerTube ziet niet wie er kijkt. Live-uitzendingen openen nog in de speler van
  PeerTube. Bij een ward gaat dit door de videopoort van de guardians.

## [2.1.2] · 2026-12-24

### Toegevoegd
- **Kijkers kunnen openbare video's aan elkaar doorgeven.** Kijken er meer mensen
  naar dezelfde video, dan delen hun browsers stukjes en hoeft je server minder te
  versturen. Staat standaard uit: zet het aan onder Beheer, Media, Video's. De
  pagina zegt kijkers dat anderen hun IP-adres kunnen vinden, met een knop om niet
  mee te doen. Betaalde berichten, berichten voor fans of vrienden en de site van
  een ward doen nooit mee. Zet voor kijkers op verschillende netwerken UDP-poort
  3478 open (zie `.env.example`).
- **Je app kan laten zien wat anderen deden.** Likes en boosts van je berichten,
  antwoorden, nieuwe volgers en uitslagen van polls (van jou, en die waarin je
  stemde) zijn nu één eigen lijst voor apps zoals Shaer, met het bericht erbij
  zodat de app erheen kan springen. Alleen jij kunt hem lezen.
- **Een volgverzoek opnieuw versturen.** Bij elk verstuurd verzoek op Connect
  staat wanneer het ging, met een knop om het nog eens te versturen; Uitgelicht
  blijft zoals het was. Nam hun server het vijf dagen lang niet aan, dan staat dat
  erbij.
- **Mensen op PeerTube kunnen je video's bekijken en volgen.** Elke site heeft daar
  een videokanaal, `@jouwnaam.video@jouwdomein`; het adres staat onder Beheer, Media,
  Video's. Nieuwe openbare video's komen daar vanzelf aan, en likes en reacties van
  PeerTube staan onder je post. De link van een post in het zoekveld van PeerTube
  plakken werkt ook. Betaalde berichten, berichten voor fans of vrienden, stille
  berichten en de site van een ward staan er nooit in.

### Opgelost
- **Meldingen bij een video volgen de taal van de lezer.** Dat een video nog wordt
  klaargemaakt, of niet omgezet kon worden, stond er altijd in het Nederlands.
- **Uitgelicht is ook aan en uit te zetten bij een volgverzoek dat nog openstaat.**
  Het vinkje ontbrak daar, terwijl die berichten wel in je Cirkel stonden.
- **Een volgverzoek blijft niet meer openstaan nadat het is aangenomen.** Miste
  Klonkt het antwoord, dan telt de eerstvolgende post die ze bij je bezorgen als
  antwoord.
- **Lijntekeningen blijven scherp.** Een PNG met strakke lijnen, zoals een logo of
  tekening, werd twee keer gecomprimeerd en daardoor wazig. Nu blijft elke lijn
  staan, ook verkleind; foto's blijven even klein. Eerder geüploade beelden moet je
  daarvoor opnieuw uploaden.

## [2.1.1] · 2026-12-23

### Toegevoegd
- **Berichten: een emoji-kiezer**, in de antwoord-editor en naast het chatveld.
  Na zwaaien of snel antwoorden zegt een melding onderaan of het verstuurd is.

### Gewijzigd
- **Lange gesprekken op het dashboard tonen hun nieuwste berichten.** "Meer
  laden" bovenaan haalt de rest terug; ongelezen berichten staan er altijd, en
  zoeken vindt nog steeds het hele gesprek. De Berichten-pagina toont alles,
  zoals altijd.
- Een open chat blijft bij het nieuwste bericht terwijl hij groeit, tot je
  omhoog scrolt. De chat zelf oogt rustiger.
- Op het label van een mixtape staat alleen tekst, geen hoes.

### Opgelost
- Pagina's als `/auth/login`, `/search` en het beheer kennen hun hele adres. De
  inlogpagina vertelde zoekmachines dat hij op `/login` stond, dat niet bestaat,
  en van taal wisselen liep daar op dezelfde plek dood.
- De tweede laadspinner is weg, en van pagina wisselen kost minder werk.

## [2.1.0] · 2026-12-23

### Toegevoegd
- **Zet je eigen video in een bericht.** Kies Video in de editor en sleep er een
  bestand van je telefoon of computer in. Klonkt zet hem om naar iets dat elke
  browser en app speelt, ook HDR van een telefoon, en haalt weg waar hij gemaakt
  is. Opslaan kan meteen: het bericht gaat vanzelf live als de video klaar is.
  Valt de verbinding weg, dan gaat het uploaden verder waar het was.
- Een video in een betaald bericht is er alleen voor wie het bericht mag lezen.
  De link ernaartoe werkt hooguit een dag.
- Beheer → Media → Video's laat zien hoeveel ruimte je video's innemen. De
  grenzen zijn `VIDEO_MAX_MB` (2 GB per video) en `VIDEO_SITE_MB` (5 GB per
  site), en Klonkt houdt altijd 1 GB vrij op de schijf. Video's staan in een map
  `video` naast je media: neem die mee in je back-ups.

## [2.0.16] · 2026-12-23

### Beveiliging
- **Een gepland bericht volgt nu dezelfde regels als een bericht dat je meteen
  plaatst.** Op het geplande moment ging een betaald bericht met de volledige
  tekst naar je volgers in plaats van alleen de teaser, een stil bericht ging
  luid de deur uit, en hashtags vielen weg.
- **Een bericht bewerken zet het niet meer open als de Patreon-koppeling is
  vervallen.** Zonder geldige koppeling verbergt de editor "betaald", "alleen
  voor fans" en "plannen", en opslaan las dat als uitgezet: een spelfout
  verbeteren maakte een betaald bericht gratis en openbaar. Zo'n bericht houdt nu
  wat het had.

## [2.0.15] · 2026-12-23

### Beveiliging
- **Een bericht voor bepaalde mensen blijft uit de openbare outbox, ook na
  bewerken op het web.** Wie zo'n bericht uit Shaer in de webeditor opende en
  "alleen voor fans" uitzette, zag de pagina dicht blijven, maar de tekst kwam
  in de openbare ActivityPub-outbox. Die volgt nu dezelfde regel als elke
  andere openbare lijst, en de editor kan zo'n bericht niet meer breder maken.

## [2.0.14] · 2026-12-23

### Beveiliging
- **Een nieuwe Klonkt is van wie de server beheert, niet van wie hem het eerst
  vindt.** De eerste die `/auth/register` invulde werd eigenaar, en bots letten
  op nieuwe sites: meerdere waren zo al geclaimd voordat de eigenaar er was. De
  pagina vraagt nu om een instelcode. Klonkt toont die in het serverlog als
  kant-en-klare link en bewaart hem in `.setup-code` naast de database, tot het
  eerste account er is. Sites die al een account hebben merken er niets van.
  Voor een onbemande installatie is er `KLONKT_SETUP_CODE`. De installer en
  `klonkt-add-instance.sh` eindigen met de link; `klonkt-setup-link.sh` toont
  hem opnieuw.

## [2.0.13] · 2026-12-22

### Opgelost
- **Een site op een emoji-domein werkt ook op Node 20.** In sommige emoji zit
  een onzichtbaar koppelteken, en Node 20 weigert zo'n domein als adres waar
  Node 24 het aanneemt. Op die site werd elk formulier geweigerd met
  "Ongeldige origin" (inloggen, posten, antwoorden), kwam de live-verbinding
  nooit tot stand en eindigde een OpenWebAuth-inlog in een 500. Klonkt leest
  zijn eigen adres nu zelf als Node dat niet kan. Andere servers op Node 20
  bereiken zo'n site nog steeds niet; daar is een nieuwere Node voor nodig.

## [2.0.12] · 2026-12-22

### Opgelost
- **Pagina's vallen niet meer om over vreemde gegevens.** Een `null` tussen de
  profiellinks gaf een 500 op de voorpagina, `/links` en `/downloads`; een
  `null` in de media van een post van elders deed dat met de hele Cirkel.
- **Rare formulierinvoer laat een verzoek niet meer hangen.** Een aanmelding
  voor de nieuwsbrief of de agenda met het e-mailveld dubbel (of als getal)
  bleef hangen tot de time-out. Elke async route die gooit toont nu de
  foutpagina.
- **Geen doorstuurlus meer op `?owt[]=`.** Een inlogtoken in lijstvorm stuurde
  de pagina eindeloos naar zichzelf.
- **De auteurslink in de outbox wijst weer naar de site**, niet naar een
  `/user/…`-pagina die er niet meer is.
- **Tijden uit de database worden als UTC gelezen.** Op een server buiten UTC
  liepen de RSS-feed, de `published`-datum van de actor en de tracks, en wat
  als ongelezen telt een of twee uur verkeerd.

### Beveiliging
- **Geen scriptinjectie meer via JSON in pagina's.** Een tracktitel, posttitel
  of weergavenaam van elders met `</script>` erin kon uit de gegevensblokken
  van een pagina breken (embedspeler, gestructureerde gegevens, sitetracks,
  guardian-status).
- **Fans-only en betaalde posts blijven achter de muur in publieke collecties.**
  Een playlist- of trackcollectie leende de titel, tekst en hoes van een
  fans-only post, en de volledige tekst van een betaalde post zonder excerpt.
  Nu leent een fans-only post niets, en een betaalde post alleen zijn teaser.

Deze kwamen uit de vergelijking van de Rust-port met Node, waar ze bewust
gerepareerd waren.

## [2.0.11] · 2026-12-22

### Gewijzigd
- **Klonkt-PAP: Laatste activiteit telt het app-gebruik mee.** In het
  instantiebeheer telt de laatste activiteit van een account nu ook de laatste
  keer dat de app (Shaer, via ActivityPub C2S) het account gebruikte, niet
  alleen moderatie en meldingen. Uitloggen in de app zet hem niet terug.

## [2.0.10] · 2026-12-22

### Gewijzigd
- **De Krant beslist zelf welke updates tellen.** De controle die updates
  overslaat die de open weergave niet kunnen raken (een ander account in een
  gefilterde Krant, posts zonder geluid bij Audio, likes op posts buiten
  beeld) draait nu in de pagina in plaats van in de service worker. Het werkt
  hetzelfde, met minder bewegende delen; twee tabbladen met dezelfde weergave
  halen elk hun eigen update op.

## [2.0.9] · 2026-12-22

### Gewijzigd
- **Het dashboard werkt per post bij, niet per vak.** Een nieuwe post schuift
  bovenaan de Krant erbij zonder dat de Krant opnieuw laadt. Ben je naar
  beneden gescrold, aan het typen of speelt er iets, dan wacht een kleine pil
  "N nieuw ↑" en voegt ze in als je erop tikt of terugscrolt. Bewerkte,
  gelikete en verwijderde posts veranderen op hun plek; een post waar je mee
  bezig bent wacht tot je klaar bent. De service worker beslist per wijziging
  of die de open weergave kan raken (een Krant gefilterd op één account slaat
  de posts van anderen over, het filter Audio posts zonder geluid) en haalt de
  Krant één keer op voor alle open tabbladen. Berichten en Connect verversen
  zichzelf in de pagina, zoals eerst.

## [2.0.8] · 2026-12-21

### Toegevoegd
- **Bewust meer laden, zonder de knop te zoeken.** Onderaan een feed laden drie
  korte tikken op de spatiebalk (binnen 800 ms), na een korte pauze, de
  volgende pagina. De toets ingedrukt houden of erop blijven hameren telt niet,
  ook niet vlak na een keer laden. Op een aanraakscherm trek je voorbij het eind tot de knop oplicht, en
  laat je los. Nog steeds geen eindeloze scroller: het laadt alleen als je het
  vraagt.

### Gewijzigd
- **Betaalde posts: je Patreon-campagne koppel je met één knop.** Beheer →
  Betaalde posts vraagt alleen nog je Patreon client id en secret, plus een
  standaardbedrag. "Koppel met Patreon" stuurt je één keer naar Patreon; het
  creator-token, je campagne en de openbare pagina komen vanzelf terug, dus het
  campagne-id en de twee tokens hoef je niet meer over te tikken. Bestaande
  koppelingen blijven werken. Sla je een andere client id op, dan vergeten we
  het oude token: koppel daarna opnieuw.

## [2.0.7] · 2026-12-18

### Opgelost
- **Goedkeuren en weigeren werkt in de app.** Een volgverzoek beantwoorden vanuit
  Shaer mislukte altijd: de server kende daar alleen adopties, dus het verzoek
  bleef openstaan. Alleen de webpagina werkte. De app, het web en het antwoord
  van een guardian op een andere server gaan nu door dezelfde code, in beide
  richtingen.
- **Een guardian ziet wie zijn kind wil volgen.** Wonen ze op dezelfde server, dan
  kwam dat verzoek nooit in de app van de guardian, en bleef het kind wachten.
  Een ja van een guardian op een andere server kwam aan maar werd niet gelezen.
- **Een guardian ziet hoe een volgverzoek ervoor staat.** Wonen een kind en zijn
  guardians op dezelfde server, dan zei de app "0 of 0 guardians approved", en
  kreeg wie al geantwoord had de knoppen opnieuw. Nu krijgt hij de echte
  telling, hoeveel er nodig zijn, en of jij al stemde.

## [2.0.6] · 2026-12-18

### Opgelost
- **Een update bereikt ook de speler.** De audiospeler en de stylesheets werden
  een jaar gecachet onder een handnummer, dus na 2.0.5 draaide een terugkerende
  bezoeker nog de oude speler: de cassette zei 41:01, de teller telde per
  nummer. Elke URL van een script, stylesheet of module draagt nu een hash
  van de inhoud: alleen een bestand dat echt veranderd is krijgt een nieuwe
  URL, dus een update laat bezoekers niet meer alles opnieuw ophalen.

## [2.0.5] · 2026-12-18

### Gewijzigd
- **De guardianpagina is gemaakt voor meer dan een persoon onder je hoede.** Een
  nieuwe indeling zet iedereen voor wie je zorgt naast elkaar, en het
  boei-logo staat op zichzelf.

### Opgelost
- **Een mixtape is weer een bandje.** Sinds 9 december deed de webspeler hem als
  playlist: nummers om uit te kiezen, en een balk voor alleen het lopende
  nummer. Nu lopen de balk en de teller weer over de hele band, spoelt een klik
  op de balk naar die plek, ook als die drie nummers verderop ligt, en is de
  lijst op de cassette, in de speler en in de Hub iets om te lezen en niet om
  uit te kiezen. Terug- en vooruitspoelen blijven de manier om te bewegen.

### Beveiliging
- **Een foto vertelt niet meer waar hij genomen is.** Een telefoon schrijft de
  plek in een foto, vaak op een paar meter, en alles onder /media is openbaar.
  Elke upload verliest nu alles naast het beeld of het geluid voordat hij
  bewaard wordt: de plek, de camera, commentaar. Er wordt niets opnieuw
  gecodeerd; een foto houdt zijn stand en zijn kleuren, een film of opname zijn
  titel, artiest en hoes. Een bestand dat niet te lezen is wordt geweigerd in
  plaats van bewaard zoals het kwam. Voor wat er al stond zoekt
  `scripts/strip-media-places.mjs` de bestanden met een plek op en maakt alleen
  die schoon.

## [2.0.4] · 2026-12-17

### Opgelost
- **Een privébericht is te melden.** Dat mislukte vanuit Shaer altijd, omdat
  Klonkt een bericht aan één persoon onleesbaar vond, ook voor die ene persoon.
  Nu kan wie het kreeg het melden. Zit de afzender op dezelfde server, dan
  krijgen de moderators de tekst van dat ene bericht en verder niets uit het
  gesprek; anders gaat de melding naar de server van de afzender.

## [2.0.3] · 2026-12-17

### Toegevoegd
- **Klonkt-PAP: leden kunnen hun eigen account opheffen.** Onder Account, of
  vanuit Shaer. Het account gaat meteen dicht en wordt na 14 dagen gewist; tot
  die tijd kun je alles downloaden, verhuizen, je bedenken of het meteen laten
  wissen. Je gebruikersnaam blijft bezet, zodat niemand je adres overneemt. Een
  kind vraagt het eerst aan zijn guardians, en die krijgen er een poort voor.
- **Klonkt-PAP: neem alles mee.** Twee downloads voor elk lid: je berichten en
  media, die een andere Klonkt kan inlezen, en je overige gegevens, met je
  gesprekken van beide kanten als gewone tekst.

### Gewijzigd
- **Een gesprek blijft heel als iemand weggaat.** Het is van iedereen die erin
  zit: je kunt ermee stoppen, maar het niet voor een ander ongedaan maken. Heft
  iemand zijn account op, dan houd jij de privéberichten die hij je stuurde, met
  de foto's erbij als hij op dezelfde server zat. Een server waar zo'n gesprek
  ligt krijgt het verzoek om de rest te wissen, en het gesprek niet.

### Opgelost
- **Een account dat elders is opgeheven, verdwijnt nu ook hier.** Klonkt negeerde
  dat bericht, dus de berichten, antwoorden en likes van wie weg was bleven
  staan. De laatste guardian van een kind blijft genoemd, zodat de grenzen van
  dat kind niet wegvallen.
- **De activiteitenlijst voor beheerders toont weer namen** in plaats van interne
  nummers.
- **Een boost intrekken werkt nu ook bij Mastodon.** Mastodon haalt een boost
  alleen weg als het intrekken hetzelfde id noemt, en Klonkt stuurde telkens een
  nieuw. Boosts van voor deze versie blijven daar staan. Trekt iemand die je
  volgt een boost in, dan verdwijnt het bericht nu ook uit je Krant.

## [2.0.2] · 2026-12-16

### Gewijzigd
- **Een app kan bewerken wie een antwoord noemt.** In Shaer kun je nu mensen
  toevoegen aan en weghalen uit de vermeldingen van een antwoord. Klonkt houdt
  zich aan een lege lijst (niemand genoemd, ook de schrijver niet), linkt
  iedereen naar zijn profielpagina en gebruikt de naam die hij voert in plaats
  van het nummer in zijn adres. Noem je in een privé-antwoord iemand in de
  tekst, dan wordt dat daar een link en staat hij niet nog eens vooraan.
- **Je kunt na het versturen nog veranderen wie een antwoord noemt.** Bewerk je
  een antwoord, dan zie je nu wie erin genoemd worden, in Klonkt en in Shaer, en
  kun je mensen weghalen of toevoegen. Wie erbij komt krijgt het als een nieuw
  antwoord; wie het al had, krijgt de bewerking. Een privébericht houdt zijn
  ontvangers.
- **Je eigen wijziging staat meteen in het draadje,** in plaats van na hooguit
  twee minuten.

### Opgelost
- **Een antwoord verwijderen of bewerken bereikt iedereen die het kreeg.**
  Noemde je meer mensen, dan hoorde alleen de eerste ervan: van een
  privébericht aan drie mensen hielden er twee wat jij verwijderd had. Klonkt
  onthoudt nu waar een antwoord heen ging. De verwijdering van een privébericht
  gaat ook niet meer naar je volgers.
- **Een ontvangen bericht volgt zijn afzender.** Bewerkt of verwijdert iemand
  een bericht aan jou, dan verandert of verdwijnt het nu ook in jouw Berichten.
  Een hulpvraag van een kind blijft bij de guardian staan, ook als hij gewist
  wordt.
- **Op een gedeelde server bereikt een antwoord de anderen daar.** Op een Klonkt
  met meer mensen kwam een antwoord aan vrienden of openbaar nooit aan bij
  iemand op dezelfde server, en een vermelding ook niet. Onder de post stond het
  alsof de schrijver van de post het geschreven had. Allebei werkt nu zoals
  tussen servers.

### Beveiliging
- **Een antwoord aan vrienden dat niemand noemt, blijft bij vrienden.** Haalde
  je iedereen uit de balk met vermeldingen, dan ging het antwoord naar het
  openbaar in plaats van naar je volgers.
- **Ook binnen één server wordt ondertekend en gecontroleerd.** Tussen twee
  accounts op dezelfde server geloofde Klonkt de afzender op zijn woord. Nu valt
  alleen het netwerk weg: de ontvanger controleert de handtekening zoals altijd.
- **Sites op één server zijn van elkaar afgesloten.** Met de nieuwe
  systemd-unit ziet een site alleen zijn eigen gegevens, en niet de database of
  `.env` van een andere. Nieuwe installaties geven de code een eigen gebruiker,
  `klonkt-deploy`: een site kan zijn code lezen maar niet veranderen, en
  `klonkt-update` draait git en npm als de eigenaar van de code in plaats van
  als root. Zie `deploy/MULTI-INSTANCE.md`.

## [2.0.1] · 2026-12-14

### Toegevoegd
- **Gerelateerde posts uit je Cirkel.** De drie gerelateerde posts onder een
  post komen nu uit je eigen site en je Cirkel samen: wat een tag deelt staat
  voorop, van wie het ook is, en wat qua datum dichtbij ligt vult aan, om en om
  eigen en Cirkel, zodat elke post zijn eigen selectie krijgt. Er staat alleen wat ook op de openbare Cirkel-pagina mag. Een
  Cirkel-kaart noemt zijn bron en opent de oorspronkelijke post; achter een
  inhoudswaarschuwing staat de waarschuwing, niet de tekst.

### Gewijzigd
- **Berichten openen als chat.** Een gesprek in het dashboard opent als chat;
  de losse pagina leest van oud naar nieuw en blijft open na een antwoord, en
  de knoppen in de chatbalk hebben weer ruimte.
- **Hub:** de kop van de mediaspeler en de titel van een bericht staan in het
  midden.
- **Krant:** een bewerkte post krijgt de kaart van zijn nieuwe link.
- **De sleutel van een afzender wordt onthouden.** Klonkt haalde bij elke
  binnenkomende activiteit de publieke sleutel van de afzender opnieuw op, vaak
  als ondertekend verzoek. Nu bewaart het sleutels 12 uur (tot 2.000
  afzenders) en haalt het alleen opnieuw op als een handtekening er niet meer
  mee klopt, hooguit eens per minuut per afzender. Een afzender die zijn eigen
  account bijwerkt, verwijdert of verhuist, wordt meteen vergeten.

### Verwijderd
- **De Ward-PWA (`/ward`).** Hij is uit main. De wardmodus en de Guardian-PWA
  blijven.

### Opgelost
- **De volumeregeling is terug** in de speler.
- **Thumbnails** starten geen ffmpeg meer voor een map of een SVG.
- **`klonkt-update`** controleert de nieuw geïnstalleerde packages streng
  voordat hij Klonkt herstart.
- **"Weet je het zeker?" wordt weer gevraagd voor je een site verhuist.** De
  vraag was een inline script, en dat houdt het content security policy
  tegen, dus het formulier ging zonder vraag de deur uit. Het gebruikt nu
  dezelfde bevestiging als de andere formulieren.
- **Het stijlblad van de antwoord-editor draagt een versie,** zodat een
  terugkerende bezoeker na een update het nieuwe krijgt in plaats van een kopie
  die tot een jaar in de cache kan staan.

### Beveiliging
- **Een nieuw wachtwoord logt overal elders uit.** Je wachtwoord resetten, of
  het wijzigen onder Account, liet alle bestaande sessies ingelogd. Terwijl je
  meestal reset omdat je denkt dat een ander binnen is, en die bleef binnen. Nu
  logt een reset alle sessies en gekoppelde apps uit, zoals Shaer; wijzigen
  logt ze allemaal uit behalve de sessie waarmee je het doet. Het noodpad
  `npm run reset-admin` doet hetzelfde. Apps vragen je opnieuw in te loggen.
- **Onze handtekening gaat alleen waar erom gevraagd wordt.** Stuurt een
  andere server een antwoord in een van je threads door, dan haalt Klonkt het
  origineel op om het te controleren. Dat adres kiest een vreemde, en Klonkt
  probeerde het na elke mislukking ondertekend opnieuw: zo kon iedereen het
  met de naam van je site eronder bij elke server laten aankloppen. Nu tekent
  het alleen als de andere server erom vraagt (401 of 403), controleert het
  dat wat terugkomt echt een antwoord op jou is, en is er een grens aan
  hoeveel van die ophaalacties één doorsturende server per doelserver kan
  uitlokken. Dezelfde 401/403-regel geldt bij het ophalen van de sleutel van
  een afzender. Een redirect naar een andere host neemt de handtekening niet
  meer mee.
- **Een wachtwoordreset verraadt niet meer wie een account heeft.** De pagina
  zei al voor elk adres hetzelfde, maar bij een bekend adres wachtte hij eerst
  op de mailserver, en dat verschil was aan de responstijd af te lezen. De mail
  gaat nu na de pagina de deur uit. Het reset-formulier zelf staat nu tien
  pogingen per 15 minuten toe.
- **Bijgewerkte afhankelijkheden.** sanitize-html 2.18.2 (verschillende manieren
  om HTML langs het filter te smokkelen), proxy-addr 2.0.8 (een vervalsbaar
  clientadres achter een proxy), nodemailer 10.6.7, express 4.22.3,
  body-parser 1.20.9 en qs 6.16.3 (denial of service), plus kleinere fixes
  dieper in de boom. Nodemailer 10 vraagt Node.js 20 of nieuwer, en dat vroeg
  Klonkt al. Nog open: uuid, waarvan de melding over v3, v5 en v6 gaat; Klonkt
  gebruikt alleen v4.
- **Twee ophaalacties komen niet meer binnen in de server.** Een boost van
  iemand die je volgt, en een site volgen via alleen het domein, haalden hun
  URL op zonder de controle die elke andere ophaalactie heeft. Wie je volgde
  kon een intern adres boosten (of een publiek adres dat naar binnen omleidt)
  en de server dat laten ophalen; op een gedeelde Klonkt kon elke account
  interne adressen aftasten door een domein te volgen dat naar binnen wijst.
  Beide weigeren nu interne adressen, op elke hop.
- **Een gedeelde Klonkt tekent alleen namens de gebruiker om wie het gaat.**
  Moet Klonkt een ophaalactie tekenen waar niemand om vroeg (de sleutel van
  een afzender, een doorgestuurd antwoord, een boost, een herstel), dan tekende
  een gedeelde Klonkt als zijn eerste site: de naam van één echte gebruiker, en
  bij authorized fetch diens rechten, onder verzoeken die hij nooit deed. Nu
  tekent hij als de gebruiker om wie het gaat: een lokale volger van de
  afzender, de eigenaar van wat er gevraagd wordt, de gebruiker die een
  activiteit noemt, de volger voor wie een boost is. Is die er niet, dan tekent
  hij niet. Wat ondertekend terugkomt telt alleen als die gebruiker het mag
  zien, en dan precies alsof het bij hem was afgeleverd, zodat een gemist
  direct antwoord toch zijn tweede kans krijgt. Een Klonkt met één eigenaar
  tekent als niemand anders past nog steeds als die eigenaar. Boosts van posts
  achter authorized fetch komen nu ook binnen.
- **Een bewaking op wiens naam onder een handtekening komt.** Elk webverzoek,
  app-token, eigen inbox en elke achtergrondtaak legt nu vast namens welke
  gebruiker hij handelt, en een ondertekende ophaalactie als iemand anders
  wordt in het log gemeld (`[AP] bewaking: …`). Voorlopig alleen melden; met
  `KLONKT_SIGNER_GUARD=enforce` wordt zo'n handtekening geweigerd (de
  ophaalactie gaat dan onondertekend), met `off` staat de controle uit.
- **Een archief kan niet meer groter uitpakken dan de server aankan.** Een
  sitearchief importeren pakte elke ingang volledig uit, zonder grens. Een zip
  van een paar honderd kilobyte kan uitgroeien tot gigabytes, dus één slecht
  archief kon de server plat leggen. Uitgepakt mag een archief nu hooguit 1 GB
  zijn, 512 MB per bestand, met hooguit 20.000 bestanden. Een archief dat
  zegt kleiner te zijn dan het is, wordt tijdens het uitpakken gestopt.
  Andere compressie dan "opgeslagen" en deflate wordt geweigerd in plaats van
  als ruwe bytes ingelezen.
- **Je privécollecties heten niet meer openbaar cachebaar.** ActivityPub-
  antwoorden stonden standaard op "openbaar, mag twee minuten bewaard worden",
  ook je inbox, berichten, likes en blokkades als een app zoals Shaer ze met
  jouw token opvroeg. Een browser of de cache van de app kon je directe
  berichten zo bewaren alsof ze openbaar waren. Een verzoek met token krijgt nu
  een privé-antwoord dat niet bewaard wordt, en elk ActivityPub-antwoord zegt
  erbij dat het van het token afhangt.

## [2.0.0] · 2026-12-09

### Toegevoegd
- **De Ward-PWA (`/ward`): het vangnet van Shaer in de browser.** Voor wards
  die de app niet kunnen of willen installeren: wie er over je waakt, of dat
  vangnet heel is (misvormd is oranje, onbereikbaar is grijs, in orde blijft
  stil), en wat er bij je guardians ligt te wachten. Een brede hulpknop en een
  versleepbare reddingsboei sturen een direct bericht naar al je guardians, met
  de echte post erbij waar je hem op liet vallen. De feed toont posts precies als
  de Krant; de composer neemt foto, geluid en video en gaat door dezelfde
  compose-poort als de app, zodat een ward met poort in de browser niet om zijn
  guardians heen kan. Een blijvende mini-speler houdt de muziek aan bij elke
  verversing, acht Shaer-themakleuren kleuren de app, en de kaarten staan in een
  licht, naadloos masonry-raster.
- **De avatarhemel achter de kaarten.** Wissel van kaarten naar een levende hemel
  van iedereen met wie je praat: recente gesprekken hangen dichter bij het
  midden. Tik op een gezicht en het gesprek opent over de hemel, sleep de
  zwaai-hand op een gezicht voor een snel antwoord of een zwaai, en start met de
  (+) in het midden een gesprek met iedereen met wie je verbonden bent. Pannen,
  knijpen om te zoomen, zoomen met muiswiel en toetsenbord; dubbeltik op een lege
  plek zet iedereen weer in beeld. Opnieuw vormgegeven in Shaer-stijl met
  matglazen kaarten.
- **My Activity.** Een nieuwe pagina in het profielmenu met alles wat je hebt
  geboost, geliket, beantwoord, geplaatst, gevolgd en geblokkeerd — met tabs,
  zoeken en boosts en likes met één klik intrekken.
- **Lay-outthema's, gekozen door de beheerder.** Een lay-out is nu een pakket
  (`src/themes/<id>/theme.json` met zijn stylesheet), gebouwd op een
  markup-contract, en de zijbalk is het eerste ingebouwde thema; die werkt ook op
  de Hub- en Fediverse-dashboards. De beheerder kiest hem in het sitebeheer.
  Bezoekers wisselen niet meer zelf van lay-out, en `?layout=` is alleen nog een
  voorproefje voor wie de site beheert. Het beheer houdt altijd de gewone kop,
  zodat een kapot thema je nooit buitensluit van de instelling waarmee je het
  uitzet. De actor noemt het gekozen thema als `shaer:theme`.
- **Fediverse-media in de gedeelde Mediaspeler.** Audio, mixtapes, video en
  embeds uit de Krant spelen in dezelfde blijvende Mediaspeler als Hub- en eigen
  media, en audio van andere Klonkts verschijnt als een Hub-tracklist.
- **Zoeken in de Hub-feed.** De Hub-feed heeft een eigen zoekbalk; het zoeken in
  de kopbalk is verborgen op de dashboards.
- **Threads, likes en friends-only antwoorden over ActivityPub (voor Shaer).**
  Replies-collecties gaan nu per niveau, en een antwoord heeft een eigen
  collectie. `/ap/users/:slug/chain?object=…` loopt een antwoordketen omhoog op de
  server, ondertekend, zodat elke bron zelf beslist of hij deze lezer antwoordt.
  Ondertekende verzoeken op de antwoorden van een note krijgen de friends-only
  antwoorden die ze mogen lezen. De eigenaar krijgt een `/liked`-collectie (AP
  §5.5) met gelikete posts, antwoorden en berichten, en gesprekslezingen dragen
  `shaer:liked`, zodat een like op een bericht in de app een herlading overleeft.

### Gewijzigd
- **De seekbalk van de cassette volgt het huidige nummer.** In plaats van één
  doorlopende tijdlijn voor de hele mixtape toont de balk het nummer dat speelt
  en gaat hij vanzelf door naar het volgende, op desktop en mobiel. Je kiest
  nummers direct in een mixtape, en de bandrollen lopen mee.
- **Boosts heet nu My Activity, en Connect is uit het profielmenu op desktop.**
  De dashboards brengen je al naar Connect.
- **Minder loze ruimte.** Strakkere witruimte in alle lay-outs, ruimte links en
  rechts in de Krant, en feedbeelden met alleen een cover vol breed op mobiel en
  half breed op desktop.

### Opgelost
- **Avatars in de wardhemel en op My Activity.** De hemel laadde avatars met een
  CORS-verzoek waar Klonkt-servers niet op antwoorden, dus je zag alleen
  beginletters; hij laadt ze nu via de site zelf. My Activity vroeg om een
  thumbnailmaat die de server niet maakt.
- **Boosts verschijnen in de Cirkel-feed op het moment dat je boostte**, en een
  boost of like vanuit de Krant intrekken werkt.
- **Hub-nummers geven hun lengte door aan de speler**, dus een tape van 41
  minuten staat niet meer op 6:10.
- **Mixtapes nemen de nummercontext van albums en playlists niet meer over**, en
  de lijst met recent gespeeld op de Hub raakt niet meer vermengd met albums met
  meerdere nummers.
- **Cassette en Mediaspeler bijgeschaafd.** Geen haperende rollen meer bij het
  wisselen van nummer; kiezen in de wachtrij op mobiel fullscreen, spoelen en
  bandrollen op iOS en het loslaten van spoelen werken; YouTube laadt
  betrouwbaar; video volgt het vegen van het mobiele paneel; de wachtrij wordt
  niet meer verticaal afgekapt; en lange tekst loopt niet meer over.
- **De herstartwaarschuwing in de MOTD verschijnt alleen als de draaiende code
  echt ouder is**, niet na een pull die alleen scripts, documentatie of tests
  raakte.
- **Het envelopje op de nieuw-bericht-knop** in het Berichten-paneel is groter.

## [1.8.0] · 2026-12-08

### Toegevoegd
- **Mixtape als eigen posttype, bediend als een echt cassettedeck.** Een mixtape
  is nu een volwaardig posttype in de composer en op de draad — één doorlopend
  bandje in plaats van een losse tracklijst. De cassette heeft draaiende
  spoelen, meeschalende bandpakketten, een strak geschaalde sticker en een
  3D-cassettedeck met 4 knoppen (**Terugspoelen**, vastklikkende **Play**,
  **Stop** die pauzeert met behoud van positie en Play weer omhoog laat komen,
  en **Vooruitspoelen** met vasthouden-om-door-te-spoelen). In MSE-browsers
  worden alle nummers achter elkaar gezet in één doorlopende seek-balk.
- **Eigen Klonkt Hub (`/hub`) en 4-koloms Fediverse-dashboard.** Hub en
  Fediverse hebben elk een eigen schaalbaar bureaublad-dashboard: 4 kolommen op
  Fediverse (Connect, Krant, Mediaspeler, Berichten) en een 3-koloms Hub
  (Klonkts-kanalenlijst, Hub-feed met compacte kop en gouden verified-badge, en
  de gedeelde Mediaspeler met *Recent op de Hub* en *Door jou gespeeld* incl.
  afspeeltellers). Op mobiel zijn er 4 tabs (*Connect | Krant | Hub | Berichten*)
  en een fullscreen speler met cassette, 16:9-video en recente-plays-tabs.
- **Eén doorlopende Mediaspeler met PiP en directe sprong naar enkele post.**
  Eigen audio, Hub-audio, Mixtapes, video en embeds (YouTube, SoundCloud,
  Spotify, Vimeo, PeerTube, Apple Music, Tidal, Deezer) lopen allemaal via één
  `pcmsAudioPlayer`, docken in de Mediaspeler op Hub/Fedi en gaan door in
  Picture-in-Picture bij wegnavigeren. Klikken op de titel in de bottom player
  op desktop opent direct die ene Hub-post (`/hub?post=...`) met zowel **Terug
  naar alle Klonkts** als **Terug naar deze gebruiker**.
- **Klonkt Hub-onboarding, live statusvenster en uitschakelen.** Via het
  statusvenster meld je je Klonkt aan bij de Hub, volg je de verificatie en
  synchronisatie live, en kun je indien gewenst netjes loskoppelen.
- **Vernieuwde kopnavigatie met standaard knop "Volg via de fediverse".**
  Uniforme kopbalk met matglas-dropdowns (meldingenbel, taalkeuze,
  gebruikersmenu), Hub/Fedi-snelkoppelingen en een standaard knop **Volg via de
  fediverse** in de header waarmee bezoekers direct hun eigen server kunnen
  invullen om te volgen.
- **Emoji Stories, één zoekvlak en fediverse-moderatie.** Emoji Stories zijn te
  bewerken en te dupliceren met bronvermelding; zoeken is één vlak dat ook
  `@naam@server`-profielen en fediverse-posts ophaalt; blokkades en verwijderde
  volgers sturen nu echt `Block`/`Undo(Block)` en `Reject(Follow)` over de draad.
- **PAP-beheer en `reset-user`-commando.** PAP-meldingen en auditregels worden
  als kaarten getoond en met `npm run reset-user` reset je gericht het
  wachtwoord van een gebruiker binnen een instantie.

### Opgelost
- **Alle afbeeldingen uit postinhoud én lightbox in Hub en Fediverse.** Extra
  afbeeldingen in de HTML van een post worden opgehaald en getoond in zowel Hub
  als Fediverse, en afbeeldingen op de Hub openen bij klikken in de lightbox.
- **Zelfherstel v23 herstelt oudere mixtapes.** Oudere tijdlijnrijen zonder
  mixtape-wrapper worden automatisch hersteld, ook buiten de nieuwste 200 rijen.
- **Afwerking van speler en dashboard.** Dropdownmenu's van de topnav blijven
  nu altijd boven de video in de Mediaspeler (en PiP); dubbele controls bij
  YouTube op desktop zijn verborgen; mobiel toont een waarschuwing dat
  ingesloten media niet op de achtergrond doorspeelt; de loskoppel-bevestiging
  op de Hub respecteert `[hidden]`; en scroll-/weergavestatus blijft bewaard bij
  wisselen tussen site, Fediverse en Hub.
- **Leesweergave zonder Lenis en automatische JS-syntaxiscontrole.** De
  leesweergave gebruikt vloeiend native scrollen zonder Lenis en alle
  client-JS wordt automatisch op geldige syntaxis en cache-busting getest.

## [1.7.2] · 2026-08-21

### Opgelost
- **Het SEO & social-paneel kon niets opslaan.** Twee regels van de
  MusicBrainz-koppeling stonden binnen de SQL-string waardoor elke opslag
  faalde; vier routetests dekken de opslag nu volledig af.

## [1.7.1] · 2026-08-21

### Opgelost
- **Adminwachtwoord resetten werkt ook bij gedeelde multi-instance opstellingen.**
  Gebruik `npm run reset-admin -- --instance <slug>` om
  `/var/lib/klonkt/<slug>/.env` te laden; het script maakt nooit een lege
  database aan wanneer het pad ontbreekt.

## [1.7.0] · 2026-08-21

### Toegevoegd
- **Je muziek reist als muziek, niet als een verwijzing ernaartoe.** Een track
  ging de draad op als een bericht met een bestand eraan, dus een andere server
  zag tekst met een bijlage en niets wat zei "dit is een uitgave van deze
  artiest". Tracks zijn nu volwaardige Audio-objecten, een album is een eigen
  object op de draad, en de outbox draagt de discografie mee. Playlists federeren
  als ActivityPub-collecties en zijn als zodanig vindbaar. De vormen volgen wat
  Funkwhale al spreekt, zodat een Klonkt-uitgave in een Funkwhale-bibliotheek
  belandt in plaats van te worden weggegooid.
- **De post is de uitgave.** Losse tracks in één post worden een collectie, de
  uitgavedatum en het MusicBrainz release-id gaan mee, en de hashtags worden uit
  de ruwe tekst gelezen in plaats van uit de opgemaakte versie — daardoor kwamen
  ze eerder als onzin binnen, of helemaal niet.
- **Claim jezelf in MusicBrainz.** Bij Beheer → Audio kun je jezelf opzoeken en
  bevestigen dat jij dat bent. De koppeling gaat als `schema:sameAs` de draad op,
  zodat andere servers je Klonkt kunnen verbinden met de artiest die je elders al
  bent.
- **De hele site als muziekkanaal.** `/tracks.xml` publiceert alles wat je hebt
  uitgebracht als één feed, voor spelers die RSS spreken en geen ActivityPub.
- **Verhuis je account, en neem alles mee (FEP-1580).** Je berichten, je audio,
  de hoezen, de playlists en de GUID's gaan mee, je volglijst reist als CSV die
  je kunt uploaden of plakken, en de guardianship verhuist vóór de follow — in de
  andere volgorde stond een ward even zonder toezicht. Een verhuisd account gaat
  op slot aan de uitgaande kant, zodat er niets nieuws vertrekt vanaf een adres
  dat je niet meer gebruikt. Het staat nu op één pagina, in stappen, in plaats
  van verspreid.
- **Een leesweergave, naast Tijdlijn en Grid.** Eén bericht vult het scherm, de
  buren staan links en rechts klaar, en het scrollen snapt naar de bovenkant van
  het volgende bericht. Elke site kiest zelf: lezen, tijdlijn, of tijdlijn op
  desktop met lezen op een telefoon.
- **Gasten loggen in met het account dat ze al hebben (OpenWebAuth).** Een fan
  meldt zich aan via zijn eigen Klonkt en wordt hier volger, geen extra
  accounthouder met nog een wachtwoord. Twee Klonkts kunnen elkaar aanmelden, dus
  dit werkt in beide richtingen.
- **Acht guardianship-poorten die echt schakelen.** Het poortenpaneel is een
  cockpit: elke poort zichtbaar, elke chip draagt zijn eigen stand, en de apps
  weten vooraf wat er dichtstaat. Antwoorden is een eigen poort, volgverzoeken
  worden bij meerderheid beslist als er meerdere guardians zijn, een ward kan
  zelf een vraag stellen, en een logboek bewaart waaróm een besluit viel.
- **Volgers eerst goedkeuren, als je dat wilt.** Een volgverzoek wacht op jouw
  ja, en tot die tijd ziet de aanvrager niets van je berichten.
- **Elke collectie pagineert.** De outbox serveert nu `first` en `last` en
  bladert echt door zijn pagina's. Funkwhale weigerde hem zonder die twee
  ronduit, dus een collectie zonder paginering was geen schoonheidsfoutje maar
  een dichte deur.
- **Gesprekken weten wat je gelezen hebt.** Ongelezen telt per gesprek, een
  lezing is een gebeurtenis in plaats van een gok, en een wachtende lezing
  antwoordt met het verschil — niet langer een hele lijst ophalen om één nieuwe
  regel te vinden.
- **Apple Music- en YouTube-playlists sluiten netjes in**, met dezelfde parsing
  als de hub en een hoogte die past bij wat je werkelijk insluit.
- **Berichten is één gesprekkenweergave.** Berichten, Gesprekken en Verzonden
  waren drie losse filters, waardoor één uitwisseling uit elkaar viel: wat jij
  stuurde stond onder Verzonden, wat terugkwam onder een van de andere twee, en
  om een draad te volgen moest je heen en weer klikken. Het is nu één
  Gesprekken-weergave waarin verzonden en ontvangen in dezelfde draad staan,
  oudste bovenaan, met jouw eigen bijdragen gemarkeerd. Er blijven vier filters
  over: Alles, Gesprekken, Activiteit en Moderatie.
- **Een gesprek vertelt waar het over gaat.** Hangt een draad aan een van je
  posts, dan staat er een link naar die post in de kop. Zonder die context is
  een antwoord in een lijst niet te plaatsen. Draden die niet over een post gaan
  lopen per persoon.
- **Posts in Berichten zien eruit als posts.** Opmaak, afbeeldingen, geluid,
  video, quote-kaarten en linkvoorbeelden worden nu net zo getoond als in de
  Krant, ook bij de berichten die je zelf stuurde — een foto die jij meestuurde
  kwam op je eigen scherm als kale tekst binnen terwijl de ander wel een plaatje
  zag.
- **De Guardian-app toont posts van je ward compleet.** Hetzelfde gat zat in de
  guardian-weergave: een post van je ward kwam binnen zonder media, quote-kaart
  of emoji, terwijl dat juist de post is die je als guardian wilt kunnen
  beoordelen. Een content warning blijft daar zoals eerder dichtgeklapt.
- **Antwoorden vanuit een gesprek.** Onder een draad staat een eigen
  antwoordvenster, de rijke editor met opmaak, media en een taalkeuze. Zwaaien
  blijft een aparte knop ernaast: een zwaai is een seintje, geen antwoord.

### Opgelost
- **De draad onder een vreemde post wordt via je eigen server opgehaald en nooit
  bewaard.** Antwoorden, like- en booststatus en de FEP-9098-emoji komen nu mee,
  en de volgende pagina wordt ook gelezen — eerder stopte een lange draad
  halverwege.
- **De snelheidsbegrenzer telde de hele site in plaats van de beller**, waardoor
  een drukke site iedereen 429's gaf. Daarbij hoort: of je een proxy vertrouwt
  hangt af van waar je draait, niet van of je in ontwikkeling of productie zit.
- **Een levende klok in het antwoord maakte van de lange poll een lus.** Het
  antwoord veranderde elke seconde, dus hij wachtte nooit — hij kwam alleen maar
  terug.
- **De editor overleeft een paginawissel.** Modules die aan elementen hangen
  starten bij elke navigatie opnieuw, dus de bewerkpagina laadt zijn editor weer
  na een terugknop, en opslaan zonder module wist niet langer wat je had
  geschreven.
- **Een slug is een lokale sleutel, geen naam op de draad.** Halve namen,
  ontbrekende namen en drie spellingen van dezelfde naam kwamen er allemaal uit
  voort dat het een voor het ander werd aangezien.
- **De cirkel viel om op een mediaveld dat geen lijst was**, en nam dan de hele
  pagina mee in plaats van dat ene bericht.
- **Mensen op privacy-strenge servers kunnen je weer volgen.** Sommige servers
  geven de publieke sleutel van een account alleen aan een ondertekend verzoek.
  Klonkt vroeg zonder handtekening, werd geweigerd, en kon daardoor het
  volgverzoek dat net binnenkwam niet controleren — dus werd dat afgewezen, en
  bleef de andere server het dagenlang opnieuw proberen. Klonkt ondertekent die
  navraag nu, en die volgers komen erdoor. Dit raakte ook al het andere dat bij
  zo'n server werd opgehaald: profielen, posts en reacties.
- **Reacties van anderen komen nu in de draad aan.** Reageerde iemand op een
  post in een gesprek waar jij bij zat, dan stuurde hun server die reactie naar
  je door — en werd hij geweigerd, omdat een doorsturende server met zijn eigen
  sleutel ondertekent en niet met die van de schrijver. Threads waren daardoor
  aan jouw kant stilletjes onvolledig. Zo'n reactie wordt nu bij de bron
  gecontroleerd in plaats van afgewezen: de post wordt opgehaald bij de server
  die hem herbergt, en alleen wat daarvandaan komt wordt bewaard. Een
  doorgestuurde verwijdering wordt nog steeds geweigerd, want een verwijderde
  post valt niet te controleren.
- **Een like of boost ziet er overal hetzelfde uit.** Dezelfde post kon in de
  Krant als geliket verschijnen en op de interact-pagina als niet-geliket, omdat
  allebei een eigen administratie bijhielden. Er is er nu één, dus de knoppen
  zijn het eens — ook voor alles wat je vóór deze versie al had gereageerd; dat
  wordt bij het bijwerken van de site automatisch meegenomen.
- **Een like vanuit een app blijft nu staan.** Een like die je in Shaer gaf werd
  wel opgeslagen, maar de app kreeg dat nooit terug, dus het hartje sprong bij de
  eerste herlaadbeurt weer uit — en omdat de app de like nooit zag, kon hij hem
  alleen opnieuw geven en nooit intrekken. Un-liken vanuit een app werkt nu.

### Beveiliging
- **Betaalde posts lekten hun volledige inhoud via de outbox en de
  volger-backfill.** De redactie zelf werkte; de queries gaven hem een rij zónder
  de kolom `paid`, dus las de poort `undefined`, liet alles door en zei niets.
  Beide queries halen nu op waarop ze beslissen, en een test bewaakt de soort
  fout in plaats van dit ene geval.
- **Fan-only posts gingen de deur uit met een publiek etiket.** Ze waren juist
  geadresseerd maar verkeerd omschreven, en zo'n tegenspraak lost een andere
  server precies de verkeerde kant op.
- **Een lek tussen sites in de tracker-export.** De ene site kon via de exporter
  bij de rijen van een andere.
- **De playlist-poort opent nu alleen bestanden van de site zelf.**
- **Een sleutel is gebonden aan de actor waarvoor hij spreekt.** Een handtekening
  wordt alleen aanvaard als de sleutel, zijn eigenaar en de actor het eens zijn;
  eerder kon een sleutel instaan voor iemand waar hij geen relatie mee had.
- **OpenWebAuth pakt PKCS#1 v1.5 zelf uit**, zonder vroege uitgang en met een
  grens op het aantal pogingen. Node heeft de padding-modus die dit deed
  verwijderd omdat die via timing lekt (CVE-2023-46809, de Marvin-aanval); het
  met de hand doen houdt het pad even lang en sluit het orakel in plaats van het
  opnieuw te openen.

- **Bijgewerkte onderdelen sluiten zeven beveiligingsadviezen.** Het zwaarste
  zat in de bibliotheek die berichten van elders opschoont: een zorgvuldig
  opgebouwd bericht kon daar een script langs krijgen, en een script dat op jouw
  pagina draait kan doen alsof het jou is. Tegelijk ging de mailafhandeling drie
  hoofdversies vooruit, wat een reeks gaten rond verzenden dichtte — waaronder
  een waarbij een geprepareerde naam commando's het gesprek met de mailserver in
  kon smokkelen, en een waarbij een bericht bij een ander domein kon belanden
  dan het geadresseerde. Aan hoe Klonkt eruitziet of werkt verandert dit niets.
  Eén advies blijft bewust staan: het gaat over een manier om identifiers te
  maken die Klonkt niet gebruikt.

## [1.6.0] · 2026-07-31

### Toegevoegd
- **Guardians (FEP-633c).** Een account kan nu onder de hoede staan van een of
  meer guardians, zoals een kind ouders heeft. Een guardian biedt aan om over
  iemand te waken; de ward accepteert in zijn eigen Berichten, en eventuele
  bestaande guardians keuren mee goed, zodat niemand zich in z'n eentje aan een
  kind kan koppelen. Eenmaal akkoord verschijnt de guardian op het actor-doc van
  de ward (`shaer:guardians`) en is die bereikbaar als de ward om hulp vraagt.
  Het bouwt op gewone ActivityPub, dus guardian en ward mogen op verschillende
  servers zitten.
- **Een Guardian-app die je kunt installeren.** Een aparte, installeerbare hoek
  op `/guardian` voor guardians: wards toevoegen en beheren, een berichtencentrum
  voor binnenkomende hulpverzoeken, en eigen meldingen voor hulpverzoeken en
  voogdij-verkeer, ook als de app dicht is.
- **Voogdij-aanvragen komen binnen in je Berichten.** Als iemand aanbiedt je
  guardian te worden, verschijnt dat in je eigen Berichten als een duidelijk item
  met Accepteren en Weigeren, zodat je antwoordt waar je toch al je berichten
  leest, niet ergens apart.
- **De eigenaar kan zijn inbox lezen via C2S.** Een GET op de inbox met de
  eigen bearer geeft recente binnengekomen posts (de accounts die je volgt) als
  Create(Note)-items, zodat een gekoppelde app (Shaer) een unified feed kan
  bouwen. Voor alle anderen blijft de inbox write-only.
- **"Meer laden" op de feeds.** Solo (home), Cirkel, Krant en Berichten laden nu
  in blokken van 72 met een "Meer laden"-knop in plaats van een harde limiet, dus
  oudere items zijn weer bereikbaar. 72 is deelbaar door 2, 3 en 4, zodat de
  grid-weergaven altijd op een volle rij eindigen. Toevoegen gaat direct (htmx),
  het zoeken en filteren in Berichten blijft over alle pagina's werken, en de knop
  verdwijnt op de laatste pagina.
- **"Interacteer via de fediverse" naast Delen.** Op een post krijgen bezoekers
  naast Delen een knop om vanuit hun eigen fediverse-server te reageren, te liken
  of te boosten (vraagt je server, en geeft het door aan jouw instance). Verborgen
  voor de site-eigenaar en als federatie uit staat.
- **FEDERATION.md (FEP-67ff).** De repo-root documenteert nu wat Klonkt op de
  lijn spreekt: ActivityPub S2S en C2S, WebFinger, HTTP Signatures, NodeInfo 2.1,
  OAuth (PKCE), de activities en objecttypes die het stuurt en ontvangt, de
  Mastodon-compatibele extensietermen, en de FEPs die het ondersteunt of volgt.
  Helpt andere implementaties om te interopereren.
- **Berichten: je peiling is afgelopen.** Als een van je eigen peilingen sluit,
  verschijnt in Berichten een "peiling afgelopen"-item met de uitslag: een balk
  per optie met percentage, plus het aantal stemmers. Het valt onder de chip
  Activiteit en is doorzoekbaar zoals de rest.
- **Berichten: scherpere filters en een zoekveld.** De filterchips zijn nu
  Berichten (@mentions en privé/DM-reacties), Gesprekken (publieke reacties),
  Activiteit (likes, boosts, follows), Moderatie (rapporten) en Verzonden, naast
  Alles. Een zoekveld filtert de lijst op afzender en berichttekst, en werkt
  samen met de actieve chip. Volledig client-side, direct.
- **De reactie-editor is visueel opgeschoond.** De werkbalk gebruikt nu dezelfde
  iconen en 32px-knoppen als de post-editor, met actieve opmaak gevuld in de
  accentkleur, een gekaderde editor-box met focus-ring, en nettere taal-,
  mention- en bijlage-chips. Eén editor-familie op de hele site.
- **De reactie-editor toont wie je adresseert (rijke reacties, fase 3).** Een
  "Aan:"-balk boven de editor toont de gesprekspartners (de auteur waarop je
  reageert plus de eerdere auteurs in de thread) als verwijderbare chips, in
  plaats van @mentions die je tekst vervuilen. Verwijder een chip en die persoon
  wordt niet meer genoemd, getagd of gepingd; mentions die je zelf typt blijven
  gewoon in de tekst staan. Een verzonden reactie bewerken houdt elke co-mention
  intact.
- **Een verzonden reactie bewerken gebruikt nu ook de rijke editor.** De
  bewerk-formulieren op Berichten en de interactiepagina openen dezelfde editor
  als nieuwe reacties (opmaak blijft, taal aanpasbaar, volledig scherm op
  telefoons). Bijlagen op de reactie overleven een bewerking onaangeroerd.
- **Media in reacties (rijke reacties, fase 2).** Sleep, plak of kies
  afbeeldingen, audio en video direct in de reactie-editor (de paperclip werkt
  op telefoons). Bestanden uploaden naar je eigen site, verschijnen als
  verwijderbare chips tijdens het schrijven, reizen als echte attachments mee op
  de gefedereerde note, en renderen in je thread. Een reactie met alleen media
  (zonder tekst) kan ook.
- **Rijke reacties (fase 1).** Reageren op fediverse-reacties (inline in de
  thread en op de interactiepagina) gebruikt nu een gedeelde rijke editor: vet,
  cursief, links, opsommingen en citaten, plus een taalkeuze voor je reactie
  (meegestuurd als language map op de note). Op telefoons opent de editor als
  volledig scherm, het patroon dat op mobiel echt werkt. Zonder JavaScript
  blijft het gewone tekstvak werken. Media in reacties is de volgende fase.
- **Trek verbonden apps in vanaf je accountpagina.** Een sectie "Verbonden apps"
  toont elke app die je via OAuth toegang gaf (naam, site, scope, laatst
  gebruikt) met een Intrekken-knop. Al eerder uitgegeven tokens verschijnen ook,
  want die stonden altijd al (gehasht) opgeslagen; het token zelf bewaren we
  nooit, dus intrekken gaat op de token-hash.
- **De account-eigenaar kan zijn eigen followers en following lezen via C2S.** De
  `followers`- en `following`-collecties blijven count-only voor het publiek
  (privacy), maar een verzoek met een C2S-bearer die op die site scoped is geeft
  nu de echte actor-URI's terug, zodat een app (Shaer) een vriendenlijst kan
  bouwen. Voor anonieme bezoekers verandert er niets.
- **App-toegang via OAuth 2.0 (ActivityPub Client-to-Server, fase 1).** Klonkt
  spreekt nu de standaard AP C2S-authenticatie, zodat native en web-apps (de
  Shaer-apps als eerste) kunnen verbinden: dynamische client-registratie
  (RFC 7591), een PKCE authorization-code-flow met een toestemmingsscherm waarop
  je kiest namens welke site de app mag posten, en bearer-tokens (gehasht
  opgeslagen, eenmalige codes). De actor-doc adverteert de OAuth- en
  uploadMedia-endpoints en `/.well-known/oauth-authorization-server` (RFC 8414)
  geeft de metadata, dus apps ontdekken alles in plaats van paden vast te
  spijkeren. Alleen publieke clients + PKCE, geen client-secrets.
- **De outbox accepteert posts van apps (C2S, fase 1 compleet).** Een
  `POST` met bearer-token naar `/ap/users/:slug/outbox` bestuurt nu je account
  vanuit een app: een bericht plaatsen, reageren, liken, boosten, volgen en dat
  allemaal ongedaan maken. Activities gaan via dezelfde bezorg-machinerie als de
  web-UI; een kale Note wordt in een Create verpakt (spec); content wordt
  gesanitized; het token is aan één site gebonden dus kan niet namens een andere
  posten. Let op: dit is ActivityPub C2S, wat de Shaer-apps spreken.
  Mastodon-clients (Ivory e.d.) gebruiken Mastodons eigen API en worden hier niet
  ondersteund.

### Opgelost
- **OAuth-toestemming geeft nu betrouwbaar over aan native apps.** Na Allow/Deny
  was de redirect naar een native custom-scheme (bijv. `com.klonkt.shaer:/oauth`)
  een gewone 302, en die negeren mobiele browsers stilzwijgend. De toestemmings-
  stap serveert nu een klein tussenscherm voor niet-http redirect-URI's dat
  automatisch doorstuurt én een "Open de app"-tikknop biedt (een tik opent de app
  betrouwbaar op Android; iOS' web-auth-sessie vangt 'm sowieso op). Web-clients
  (http/https) krijgen nog steeds een 302.
- **Bezoekers kunnen reageren op de eigen reacties van de site-eigenaar.** De
  knop "reageer via de fediverse" verscheen alleen bij reacties van anderen; bij
  de eigen reacties van de site in een thread kregen bezoekers niets, waardoor
  je de auteur niet vanaf je eigen instance kon beantwoorden.

## [1.5.0] · 2026-07-18

### Toegevoegd
- **Berichten: je reacties en meldingen op één pagina.** Eén Berichten-tab
  vervangt Reacties en Meldingen. Eén stroom met filterchips (Alles, Gesprekken,
  Activiteit, Verzonden): je eigen verzonden reacties staan mee in het gesprek
  (met bewerken en verwijderen), likes en boosts op dezelfde post groeperen tot
  één regel, privéreacties dragen een slotje, en items nieuw sinds je laatste
  bezoek krijgen een stip. De interactie-bookmarklet verhuisde mee. Oude
  /fediverse- en /notifications-links leiden door naar /messages.
- **Connect: wie je volgt en wie jou volgt op één pagina.** Eén Connect-tab
  vervangt de aparte Volgend- en Volgers-pagina's, met per connectie de richting
  (volgend →, volger ←, wederzijds ↔) en, voor accounts waaraan je bezorgt,
  wanneer ze voor het laatst bereikt zijn. Accounts die je niet meer bereikt
  schuiven naar een ingeklapte "Niet bereikbaar"-sectie om op te ruimen. Oude
  /following- en /followers-links leiden door naar /connect.
- **Modereer inkomende reacties op je eigen posts.** Als site-eigenaar kun je een
  reactie nu uit je thread verwijderen (en die blijft weg: opnieuw bezorgen en
  thread-aanvulling worden geblokkeerd door een tombstone) en rapporteren bij de
  server van de auteur, rechtstreeks vanuit de thread. Werkt ook voor
  privéreacties, die niet via de fediverse-interactieflow te behandelen zijn.

### Opgelost
- **Een geboostte videopost houdt zijn video in de Cirkel.** Een video-only post
  (Loops.video) boosten sloeg hem op zonder media, waardoor de Cirkel een kale
  teksttegel toonde in plaats van een videothumbnail; opnieuw boosten kon de
  video zelfs wissen uit een al-gecachte kopie. Boosts dragen nu de volledige
  getypeerde media mee, en een refresh wist gecachte media nooit meer.
- **De titel van de interactiepagina volgt je taal.** "Interacteer via de
  fediverse" stond hardcoded in het Nederlands in het browsertabblad, ook op een
  Engelstalige site.
- **Het Apple Music-icoon lijkt weer op het Apple-logo.** Het oude icoon was een
  verminkte vorm.
- **Statistiekkolommen verspringen niet meer in de 30- en 90-dagenweergave.**
  Kolommen zonder datumlabel klapten iets in; elke kolom houdt nu zijn
  labelregel.
- **Privéreacties staan niet meer op de publieke postpagina.** Een followers-only
  of directe (DM-)reactie op je post werd voor iedereen in de publieke thread
  getoond. Inkomende reacties slaan nu hun fediverse-adressering op; de publieke
  thread toont alleen publieke en unlisted reacties. Privéreacties bereiken je
  nog steeds via meldingen, mét de post waar ze bij horen.
- **Kale video/audio-embeds lopen niet meer buiten de kolom.** Een `.webm` /
  `.mp4` / `.mp3`-speler past nu netjes in de kolombreedte, net als de
  iframe-embeds; de breedte-regel gold voorheen alleen voor `iframe`.

## [1.4.0] · 2026-07-14

### Toegevoegd
- **Volgerslijst met bezorgstatus.** Een nieuw Fediverse-tabblad laat zien wie je
  volgt en wanneer elk account voor het laatst bereikt is, zodat dode accounts
  opvallen en je ze na een check kunt verwijderen.
- **Kale media-links spelen direct af.** Een losse `.webm`, `.mp4` of `.mp3` wordt
  nu een echte speler in plaats van een dode link.
- **Hashtags, links en mentions zijn ook op je site klikbaar.** `#tags`, URLs en
  `@mentions` in een post worden nu links op de site zelf, niet alleen op de
  gefedereerde kopie. Mentions worden één keer bij opslaan opgezocht, dus pagina's
  blijven snel.

### Opgelost
- **Reacties, verwijderde reacties en bewerkte reacties komen altijd aan.** Ze
  verdwenen als een server even onbereikbaar was; ze gaan nu via de retry-wachtrij,
  net als posts.
- **Videothumbnails voor meer video's.** Covers van video's met hun metadata
  achteraan (Loops.video, telefoon-exports) krijgen nu een thumbnail in plaats van
  niks.
- **Een cover die alleen een video is, toont nu een posterbeeld op de postpagina.**
  Hij blijft niet meer leeg in de Solo-weergave.
- **De geïnstalleerde app toont geen oude data meer bij een wankele start.** Een
  koude start op een slechte verbinding ververst nu, in plaats van een verouderde
  pagina te tonen.
- **De Updates-pagina volgt jouw branch.** Draai je de stable-branch, dan zie je
  niet langer de wijzigingen van main als "nieuwste".

## [1.3.5] — 2026-07-04

### Opgelost
- **Polls behouden hun cover als ze geboost worden.** Een poll met muziek of een
  embed federeerde zonder cover, waardoor een geboooste poll een leeg vak toonde;
  de cover reist nu mee.
- **De Updates-pagina van de Android-app toont wat er écht te installeren valt.**
  Hij las de nieuwste release-branch, die korte tijd vóór kon lopen op de
  telefoon-build — bijwerken installeerde dan dezelfde versie opnieuw. Hij leest
  nu de versie van de telefoonbundel zelf.

## [1.3.4] — 2026-07-04

### Opgelost
- **Boosts die hun cover kwijt waren krijgen 'm automatisch terug.** Posts die
  je vóór de cover-fix boostte waren zonder artwork opgeslagen; die worden bij
  de volgende herstart eenmalig ververst. Is de thuis-server van een post op dat
  moment even onbereikbaar, dan wordt het bij volgende herstarts opnieuw
  geprobeerd in plaats van voorgoed overgeslagen. Een post opnieuw boosten
  ververst nu ook de opgeslagen kopie (cover, inhoud) — vanuit de feed én de
  interact-pagina.

## [1.3.3] — 2026-07-03

### Opgelost
- **Geboooste muziekposts houden hun cover.** Als je een nummer boostte van
  iemand die je niet volgt, ontbrak de cover; die verschijnt nu wel, net als bij
  mensen die je wél volgt.

## [1.3.2] — 2026-07-02

### Opgelost
- **De Updates-pagina werkt nu in de Android-app.** Hij toont voortaan de
  nieuwste beschikbare versie, en de bijwerk-knop downloadt en installeert die
  direct op je telefoon (je posts en instellingen blijven staan).

## [1.3.1] — 2026-07-02

### Opgelost
- **Muziek blijft op Android doorspelen in de achtergrond.** Als een nummer
  afliep terwijl je telefoon op slot zat of de app in de achtergrond stond,
  startte het volgende nummer en stopte het na een seconde weer. De speler
  voert de wachtrij nu als één doorlopende stream aan, waardoor het doorgaan
  naar het volgende nummer niet meer telt als "nieuw" afspelen dat de browser
  mag pauzeren.

## [1.3.0] — 2026-07-02

### Toegevoegd
- **Kies een lichte of donkere deel-kaart.** De automatisch gemaakte deel-afbeelding volgt je
  site-thema; onder Beheer → SEO kun je 'm nu geforceerd licht of donker zetten.
- **Een vermelding is nu een melding.** Als iemand op de fediverse je noemt in een post — ook
  eentje die geen reactie op jou is — verschijnt dat in je fediverse-meldingen met een link naar
  het origineel.
- **Cover-art op openbaar gedeelde audio.** Een track die je openbaar op de fediverse deelt draagt
  nu z'n cover-art mee (of de post-cover), zodat audiospelers die artwork ondersteunen die tonen in
  plaats van een leeg vlak.
- **Rapporteer een post op de fediverse.** Vanaf een fediverse-post kun je die nu melden bij de
  moderators van de eigen server van die post, met een optionele reden — en meldt iemand jouw site,
  dan verschijnt die melding in je fediverse-meldingen.
- **Stel de taal van een post in.** Kies in welke taal je een post schreef — op de fediverse
  werkt daarmee het taalfilter van de tijdlijn en de vertaal-knop.
- **Alt-tekst voor afbeeldingen.** Geef je cover een beschrijving (en inline-afbeeldingen behouden
  hun eigen alt-tekst) — die federeert mee naar de fediverse en laat schermlezers de afbeelding beschrijven.
- **Noem mensen in een post.** `@gebruiker@server` in een post linkt nu naar hun profiel en stuurt
  ze een melding op de fediverse — ook als ze je niet volgen — net als een vermelding in een reactie.
- **Korte video's in de feed spelen automatisch af en loopen.** Een geanimeerde cover of een korte
  (≤30s) clip in de News-feed speelt nu automatisch geluidloos in een lus, als een GIF; langere
  video's houden hun bediening.
- **Stem op fediverse-polls.** Een poll van een account dat je volgt verschijnt nu in de News-feed
  met opties en de huidige resultaten, en je kunt je stem uitbrengen — die federeert terug zoals een
  gewone Mastodon-stem.
- **Maak je eigen polls.** Een post kan nu een poll bevatten (enkel- of meerkeuze, met een looptijd).
  Die federeert als een echte fediverse-poll, dus je Mastodon-volgers kunnen stemmen vanuit hun eigen
  app; de live-resultaten staan op de post en de poll sluit zichzelf zodra de tijd om is.

### Gewijzigd
- **Audio openbaar delen is nu onomkeerbaar.** Zodra een track openbaar op de fediverse is gedeeld,
  is het bestand verspreid — weer "sluiten" zou schijnveiligheid zijn. De editor vergrendelt de keuze
  na het openen en waarschuwt je voordat je 'm aanvinkt.

### Opgelost
- **Remote video's tonen een preview-frame.** Een video in de News-feed of op een Cirkel-tegel
  (bv. van Loops of PeerTube) verscheen als zwart vlak tot je op afspelen drukte; er staat nu een
  echt poster-frame. (Langere video's houden bewust hun bediening — alleen clips onder de 30
  seconden spelen automatisch als een GIF.)
- **Vermeldingen, hashtags en links tussen haakjes werken nu.** Een vermelding als
  `(@gebruiker@server)`, een `(#hashtag)` of een URL tussen haakjes federeerde als platte tekst —
  en de genoemde persoon kreeg nooit een melding. Ze linken (en melden) nu net als zonder haakjes.
- **Kale webadressen worden links op de fediverse.** Een losse URL in een post of reactie federeert
  nu als klikbare link in plaats van platte tekst.

## [1.2.0] — 2026-07-01

### Toegevoegd
- **PeerTube-video's in de feed.** Een PeerTube-link in een post toont nu een ingesloten speler in de
  News-feed, net zoals YouTube, Spotify en SoundCloud al deden.
- **Lichte deel-afbeeldingen.** Sites met een licht standaardthema krijgen nu een bijpassende lichte
  Open Graph-kaart bij het delen van een pagina, in plaats van altijd een donkere.
- **Je eigen bezoeken buiten de statistieken laten.** Als beheerder kun je nu je eigen IP-adres
  uitsluiten van je sitestatistieken, voor een eerlijker beeld van echte bezoekers.
- **Rechtsklik "Opslaan" is uitgeschakeld op covers, afbeeldingen en video's** — een lichte drempel
  zodat de artwork niet met één klik op te slaan is (frictie, geen bescherming).

### Opgelost
- **Geanimeerde video-covers tonen nu overal correct.** In de Cirkel en het raster konden ze
  verschijnen als een kapotte afbeelding of een leeg vak; ze tonen nu als een echte doorlopende video
  die het vierkant vult, gecentreerd. Rechtsklikken op een cover geeft het normale link-menu in plaats
  van de video-bediening van de browser.
- **Iemand volgen blijft niet meer hangen.** Een volg-verzoek waarvan de eerste bezorging faalt (de
  andere server even onbereikbaar) wordt nu automatisch opnieuw geprobeerd, in plaats van eeuwig op
  "in behandeling" te blijven staan.
- **Geboooste posts tonen hun echte tekst** in de Cirkel, in plaats van een "RE: <link>"-prefix.
- **Steviger fediverse-afhandeling** — strengere handtekening-controles op inkomende activiteit,
  blokkades dekken nu ook een boost van een geblokkeerde auteur, en het synchroniseren van gepinde
  posts racet niet meer als je snel achter elkaar opslaat.

## [1.1.0] — 2026-06-30

### Toegevoegd
- **Geanimeerde covers spelen overal soepel.** Upload een geanimeerde WebP als cover en Klonkt maakt
  er ook een geluidloze, doorlopende video van. iOS Safari — waar geanimeerde WebP hapert — krijgt de
  soepele video, elke andere browser houdt de scherpe WebP, en op de fediverse federeert de cover als
  een video die in Mastodon en z'n apps speelt. Te zien op de post, het grid, de feed en gerelateerde posts.
- **Mediabibliotheek (Beheer → Media).** Zie elke geüploade afbeelding, waar elke wordt gebruikt,
  kopieer de URL, en ruim ongebruikte bestanden in één klik op — inclusief de overgebleven video/poster
  van een geanimeerde cover. Afbeeldingen, Audio en Playlists delen nu één tab-balk.
- **Deel-knop** onderaan elke post (native deelmenu, of link kopiëren).
- **Vervang het audiobestand van een track** zonder de track opnieuw aan te maken.
- **Muziek op de fediverse (eerste stap).** Audio-posts dragen nu schema.org *MusicRecording* /
  *MusicAlbum*-data, en een per-post-schakelaar kan een gehoste track delen als een echte
  fediverse-audiobijlage die in de feeds van volgers speelt.

### Gewijzigd
- **Nettere embeds op Mastodon.** Een post met een YouTube/Spotify/SoundCloud-link laat Mastodon nu
  z'n player-kaart tonen; link-only tracks delen hun streaming-links. De cover blijft zichtbaar in
  andere Klonkt-feeds. (Op je eigen site verandert niets — de speler en cover renderen zoals voorheen.)
- **Cirkels blijven gesynct op de fediverse-manier** — bewerkingen en gemiste posts lopen automatisch
  bij via standaard ActivityPub, zodat een Cirkel niet meer uit sync raakt.
- **Alles wat Klonkt federeert is nu valide AS2 / JSON-LD**, bewaakt door een test, zodat striktere
  servers het accepteren.
- De tracklijst staat **nieuwste eerst**.

### Opgelost
- **Geanimeerde WebP-covers worden niet meer tot één frame bevroren** (de crop-editor en de
  thumbnailer maakten ze statisch).
- **Link-only tracks** (Spotify/YouTube, geen geüpload bestand) zijn weer in een post in te voegen.
- **Link-previews** (og:image / Twitter-kaart) gebruiken nu absolute afbeeldings-URL's, zodat ze op
  Signal, WhatsApp en andere scrapers verschijnen.
- Diverse **fediverse-bezorgings-fixes**: covers/links worden geen zwarte tegel meer op Mastodon, rauwe
  audiobestanden vervuilen geen post die al een speler heeft, en dode links van een hernoemde remote
  post helen zichzelf.
- De **mobiele feed** laadt covers op volledige resolutie; lange titels breken af i.p.v. over te lopen.
- **Self-host-updates** zijn betrouwbaarder: de installer opnieuw draaien behoudt je kanaal, en de
  updater herstart niet meer (of claimt geen update) als je al up-to-date bent.

## [1.0.0] — 2026-06-30

### Toegevoegd
- **Klonkt zit nu op de fediverse (ActivityPub).** Je site is een echt
  fediverse-account: mensen op **Mastodon** — of een andere **Klonkt** — kunnen je
  volgen, en je berichten komen in hun feed. Je kunt zelf accounts volgen en hun
  berichten lezen in een **News**-feed, **notificaties** krijgen, en berichten **liken,
  boosten en erop reageren**. Inkomende activiteit wordt geverifieerd, dus nep-reacties,
  -likes en -volgers worden geweigerd.
- **Iedereen kan vanaf de fediverse op je berichten reageren, ze liken of boosten** —
  bezoekers reageren vanuit hun eigen account (ze vullen alleen hun server in); een
  account op jouw site is niet nodig.
- **Circles**: volg andere Klonkt-sites en toon elkaars openbare berichten in je
  Circle — decentraal, zonder centraal platform.
- **Gevoelige (NSFW) berichten** met je eigen waarschuwingstekst: vervaagd met
  klik-om-te-tonen op de hele site, en getoond als inhoudswaarschuwing op de fediverse.
- **Blokkeer** een account of een heel domein waar je liever niets van hoort.
- Zoeken vindt nu ook **tracks** (op titel, artiest en album), direct af te spelen vanuit
  de resultaten met een link naar het bericht waarin ze voorkomen — en bij berichten zoek
  je al terwijl je typt.
- **Live thema-voorbeeld** in Beheer → site-instellingen: accent, thema en palet worden
  direct bijgewerkt, nog vóór je opslaat.
- Geüploade afbeeldingen worden automatisch geoptimaliseerd naar **WebP** voor snellere
  pagina's.
- Een ruimere **schrijfervaring op mobiel**: tik om een afleidingsvrije, schermvullende
  editor te openen, met de opmaakbalk die boven het toetsenbord in beeld blijft.

### Gewijzigd
- **Paletten teruggebracht naar 8**: het neutrale **Klonkt** (goud accent) is de nieuwe
  standaard, plus zeven volkleurige thema's — **Forest**, **Ocean**, **Teal**, **Lilac**,
  **Sunset**, **Candy** en **Amber**.

### Verwijderd
- **Hub-modus** — Klonkt is nu **solo of Circles**; je bouwt een collectief of label
  via **Circles** (gefedereerde, zelfstandige sites).
- **Eigen reacties en Google-login** — reageren, liken en boosten loopt nu volledig
  via de fediverse.
- **Lokale favorieten (♥)** — vervangen door de ⭐ fediverse-like.

### Opgelost
- De mini-speler springt en scrollt naar de track die speelt — ook vanuit een album of
  afspeellijst — en houdt die gemarkeerd.
- Lege album-/afspeellijst-covers vallen nu terug op de cover van de eerste track.
- Een profielfoto die na de overstap naar **WebP** kapotging in de koptekst, herstelt
  zichzelf nu.
- Veel verbeteringen aan de **mobiele berichten-editor**: betrouwbaar scrollen, een
  opmaakbalk die op z'n plek blijft, geen pagina-sprongen als je op een knop tikt, en een
  Opslaan-balk die net boven het toetsenbord zit.

## [1.0.0-beta.2] — 2026-06-19

Eerste release waarbij we de versie actief bijhouden (te zien in de footer — klik erop voor
deze pagina).

### Toegevoegd
- Releasetracking: het versienummer in de footer linkt naar deze wijzigingenpagina.
- Acht premiumfuncties (achter **Patreon**): nieuwsbrief/mailinglijst, download-voor-e-mail,
  release-planning + previews alleen voor fans, **EPK**/perskit, pro-statistieken,
  link-in-bio + klikstatistieken, insluitbare speler, en showagenda + houd-me-op-de-hoogte.
- Nieuwsbrief-aanmeldveld in de footer (aan/uit in Beheer → Instellingen).
- **SMTP**-instellingen in te stellen in Beheer → Instellingen (geen aanpassing van een
  configuratiebestand meer nodig), met een testmail-knop.

### Gewijzigd
- Nettere instellingenformulieren (gestapelde labels, volledig brede invoervelden).
- **EPK**/perskit toont de top 10 meest beluisterde tracks.
- Mooiere 404-pagina (mobielvriendelijk) en duidelijkere inlogfoutmeldingen.

### Opgelost
- De sitebrede audiospeler laadde geen enkele track.
- Knoptekst werd onleesbaar bij hover.
- Datumkiezers volgen nu het thema.
- Vooruit/terug-navigatie toont geen dubbele koptekst meer.
