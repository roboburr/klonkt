# Verder spelen op een andere Klonkt

Wie ergens naar een nummer luistert, kan op zijn eigen Klonkt verder luisteren, op
dezelfde seconde. Dat is een gewone link:

    https://<eigen klonkt>/authorize_interaction
        ?uri=<adres van de post>
        &play=<hoeveelste nummer, vanaf 0>
        &title=<titel van het nummer>
        &at=<seconde>

- `uri` is de post zelf: het webadres of het ActivityPub-id. De eigen Klonkt haalt die
  op en speelt de bestanden via zijn eigen server.
- `play` maakt er een speelverzoek van. `title` wijst het nummer aan en wint van `play`,
  want niet elk nummer van een post staat in de fediverse-versie. Allebei mogen ernaast
  zitten: dan begint het bij het eerste nummer.
- Het adres is hetzelfde waarop elke fediverse-server een post van elders opent. Wie
  `play` niet kent toont dus gewoon de post.

De Klonkt stuurt door naar `/player`, een venster met alleen de speler. Een Klonkt opent
de link zelf zo, en een andere site (de Hub) kan dat ook:

    window.open(link, 'klonkt-player', 'popup,width=400,height=720');

Wie niet is ingelogd logt eerst in. Het adres van de eigen server onthoudt een Klonkt in
`localStorage.pcmsFediServer`, dezelfde plek als bij volgen en antwoorden; vraag er een
andere site zelf om.

Heeft die Klonkt al een speler open (een kamer, zie hieronder), dan speelt het daar en
is het nieuwe venster de afstandsbediening.

## Binnen je eigen Klonkt

Daar is geen link nodig.

- **Vensters van dezelfde browser** regelen het onderling, ook voor bezoekers. Er is geen
  server bij betrokken. Zie `src/assets/js/player-windows.js`.
- **De kamer**: wie het eerst `/player` opent is de plek waar het geluid vandaan komt. In
  elke andere browser waar je bent ingelogd zijn de knoppen dan een afstandsbediening.
  Browsers kunnen elkaar zelf niet vinden, dus je Klonkt geeft de berichten door
  (`/ws/player`, `src/services/PlayerRooms.js`). Hij onthoudt niet wat er speelt.
- 'Hier luisteren' verhuist de kamer. Elke kamer heeft een eigen nummer, zodat er later
  meer naast elkaar kunnen bestaan. Nu is er een per gebruiker.

## Op bezoek bij een andere Klonkt

Staat je kamer open en volg je vanuit de Cirkel, de Krant of 'Je volgt' een link naar een
andere Klonkt, dan bedient de pagina daar ook je kamer.

1. Bij de klik maakt je browser een kaartje, meldt dat bij je eigen Klonkt
   (`POST /player/lend`) en zet het achter de `#` van de link. Dat deel van een adres gaat
   nooit naar een server. Het geldt twee minuten, een keer, en alleen vanaf dat adres.
2. De pagina daar haalt het uit de adresbalk en verbindt rechtstreeks met jouw Klonkt
   (`/ws/player/visit`). Ze krijgt een sleutel terug, voor alle vensters van die site.
3. Start je daar iets, dan stuurt ze het adres van de post. Jouw Klonkt haalt die op en
   speelt de bestanden via zijn eigen server, zoals bij doorgeven hierboven. De poorten
   van een ward gelden dus gewoon.

Het is de code van een ander, dus ze mag weinig: afspelen, pauzeren, volgende, vorige,
spoelen, sluiten, en vragen om muziek van haar eigen adres. Ze ziet dat er iets speelt en
hoe ver het is; een titel krijgt ze alleen van wat daar is gestart. De rest van je wachtrij
ziet ze niet.

De sleutel vervalt als je de kamer sluit (na een halve minuut, want hij kan herladen) en
anders na een dag. Verhuist de kamer naar een andere browser, dan blijft hij gelden. Met
'Hier luisteren' gooit de pagina hem weg.

Welke links een Klonkt zijn ziet je Klonkt aan het adres van het account (`isKlonkt` in
`src/services/cirkel-card.js`). Klonkt-PAP heeft deze deur niet. De regels staan in
`src/services/PlayerRooms.js`, de pagina in `src/assets/js/player-visit.js`.
