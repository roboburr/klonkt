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
