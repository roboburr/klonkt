# Änderungen — Klonkt

Alle nennenswerten Änderungen an Klonkt. Das Neueste oben.
Versionen folgen [SemVer](https://semver.org/lang/de/) (`1.0.0-beta.N` während der Beta).

## [Unreleased]

## [2.2.1] · 2026-12-24

### Hinzugefügt
- **Nimm deinen Player mit.** Ist dein Player offen und folgst du aus deinem Zirkel, der
  Zeitung oder „Du folgst" einem Link zu einem anderen Klonkt, steuern die Abspiel- und
  Warteschlangenknöpfe dort deinen eigenen Player. Das steht dann dabei, und mit „Hier
  hören" läuft es doch dort. Die andere Seite erfährt nur den Titel von Musik, die du dort
  gestartet hast, und ihr Server ist nicht beteiligt. Es endet, wenn du deinen Player
  schließt.

### Behoben
- **Vom Player zum Beitrag.** Bei einem Titel auf einem Album oder Mixtape findet der
  Player den Beitrag jetzt auch, wenn du ihn auf der Startseite gestartet hast.

## [2.2.0] · 2026-12-24

### Hinzugefügt
- **Dein Player ist ein Raum.** Öffne das Player-Fenster in einem Browser, und von dort
  kommt der Ton. In jedem anderen Browser, in dem du angemeldet bist, auch auf dem
  Telefon, bedienen die Knöpfe dann diesen Player. „Hier hören" holt die Musik an
  derselben Sekunde zu dir. Nur dein eigenes Klonkt gibt die Nachrichten weiter, und es
  speichert nicht, was du hörst.
- **Eine echte Warteschlange.** Neben jedem Titel, Album und Mixtape ist ein Knopf, um es
  in die Warteschlange zu legen. Es läuft nach dem aktuellen Titel, oder zuerst, wenn du
  das möchtest. Du kannst Titel wieder entfernen, und was du hinzugefügt hast, bleibt,
  wenn du etwas anderes startest.
- **Der Player merkt sich, wo du warst.** Schließe dein Klonkt und öffne es innerhalb
  eines Tages wieder: Derselbe Titel steht an derselben Sekunde bereit, ein Klick
  spielt weiter.
- **Ein Player für alle Fenster.** Ist dein Klonkt in mehreren Fenstern oder Tabs offen,
  zeigt jedes, was läuft, und du kannst überall pausieren, überspringen und spulen.
  Nur eines macht Ton. Schließt du es, spielt ein anderes weiter.
- **Der Player im eigenen Fenster.** Der Knopf neben der Lautstärke öffnet ein kleines
  Fenster nur mit dem Player. Was du auf einer Seite startest, läuft dann dort.
  Schließt du es, stoppt die Musik.
- **Auf deinem eigenen Klonkt weiterhören.** Hörst du auf dem Klonkt von jemand anderem,
  geht es an derselben Sekunde in deinem eigenen Player weiter. Andere Seiten können
  das mit einem Link ebenfalls anbieten, siehe `docs/player-handover.md`.

### Behoben
- **Weiter begann mittendrin.** Hielt der Browser die Musik nach dem Laden einer Seite
  zurück und du drücktest auf Weiter, begann der nächste Titel dort, wo der vorige
  gewesen war.

## [2.1.4] · 2026-12-24

### Hinzugefügt
- **Deine App kann eine Folgeanfrage erneut senden.** Apps wie Shaer sehen, wann jede
  Anfrage rausging und ob sie ankam, und können sie noch einmal senden, wie der Knopf
  unter Connect.

## [2.1.3] · 2026-12-24

### Hinzugefügt
- **PeerTube-Videos in deinen News.** Folge einem Kanal oder Konto auf PeerTube und
  die neuen Videos stehen dort, mit Bild und Länge, und laufen im Player von Klonkt.
  Die letzten kommen gleich mit, wenn du anfängst zu folgen. Dein Server holt das
  Video, PeerTube sieht also nicht, wer zuschaut. Live-Übertragungen öffnen weiter im
  Player von PeerTube. Bei einem Ward geht das durch das Video-Tor der Guardians.

## [2.1.2] · 2026-12-24

### Hinzugefügt
- **Zuschauer können öffentliche Videos aneinander weitergeben.** Schauen mehrere
  Leute dasselbe Video, teilen ihre Browser Stücke davon und dein Server muss
  weniger senden. Standardmäßig aus: einschalten unter Verwaltung, Medien, Videos.
  Die Seite sagt den Zuschauern, dass andere ihre IP-Adresse finden können, mit
  einem Knopf, um nicht mitzumachen. Bezahlte Beiträge, Beiträge für Fans oder
  Freunde und die Seite eines Wards machen nie mit. Für Zuschauer in verschiedenen
  Netzwerken den UDP-Port 3478 öffnen (siehe `.env.example`).
- **Deine App kann zeigen, was andere getan haben.** Likes und Boosts deiner
  Beiträge, Antworten, neue Follower und Ergebnisse von Umfragen (deinen und
  denen, bei denen du abgestimmt hast) sind jetzt eine private Liste für Apps
  wie Shaer, mit dem Beitrag dabei, damit die App dorthin springen kann. Nur du
  kannst sie lesen.
- **Eine Folgeanfrage erneut senden.** Bei jeder gesendeten Anfrage unter Connect
  steht, wann sie gesendet wurde, mit einem Knopf, um sie noch einmal zu senden;
  Hervorgehoben bleibt, wie es war. Hat der andere Server sie fünf Tage lang nicht
  angenommen, steht das dabei.
- **Leute auf PeerTube können deine Videos ansehen und ihnen folgen.** Jede Seite hat
  dort einen Videokanal, `@deinname.video@deinedomain`; die Adresse steht unter
  Verwaltung, Medien, Videos. Neue öffentliche Videos kommen dort von selbst an, und
  Likes und Kommentare von PeerTube erscheinen unter deinem Beitrag. Den Link eines
  Beitrags in die Suche von PeerTube einzufügen geht auch. Bezahlte Beiträge,
  Beiträge für Fans oder Freunde, stille Beiträge und die Seite eines Wards sind nie
  dabei.

### Behoben
- **Hinweise bei einem Video folgen der Sprache des Lesers.** Dass ein Video noch
  vorbereitet wird oder nicht umgewandelt werden konnte, stand dort immer auf
  Niederländisch.
- **Hervorgehoben lässt sich auch bei einer noch ausstehenden Folgeanfrage ein- und
  ausschalten.** Das Kästchen fehlte dort, obwohl die Beiträge in deinem Zirkel
  standen.
- **Eine Folgeanfrage bleibt nicht mehr offen, nachdem sie angenommen wurde.** Hat
  Klonkt die Antwort verpasst, zählt der nächste Beitrag, den sie dir zustellen,
  als Antwort.
- **Strichzeichnungen bleiben scharf.** Ein PNG mit harten Linien, etwa ein Logo oder
  eine Zeichnung, wurde zweimal komprimiert und dadurch unscharf. Jetzt bleibt jede
  Linie erhalten, auch verkleinert; Fotos bleiben so klein wie bisher. Früher
  hochgeladene Bilder musst du dafür noch einmal hochladen.

## [2.1.1] · 2026-12-23

### Hinzugefügt
- **Nachrichten: eine Emoji-Auswahl**, im Antwort-Editor und neben dem Chatfeld.
  Nach dem Winken oder einer schnellen Antwort sagt ein Hinweis unten, ob es
  gesendet wurde.

### Geändert
- **Lange Unterhaltungen im Dashboard zeigen ihre neuesten Nachrichten.** "Mehr
  laden" oben holt den Rest zurück; Ungelesenes ist immer zu sehen, und die
  Suche findet weiterhin die ganze Unterhaltung. Die Nachrichten-Seite zeigt
  alles, wie bisher.
- Ein offener Chat bleibt bei der neuesten Nachricht, während er wächst, bis du
  nach oben scrollst. Der Chat selbst wirkt ruhiger.
- Auf dem Etikett eines Mixtapes steht nur Text, kein Cover.

### Behoben
- Seiten wie `/auth/login`, `/search` und die Verwaltung kennen ihre volle
  Adresse. Die Anmeldeseite nannte Suchmaschinen `/login`, das es nicht gibt, und
  der Sprachwechsel endete dort in derselben Sackgasse.
- Der zweite Ladekreis ist weg, und der Seitenwechsel braucht weniger Arbeit.

## [2.1.0] · 2026-12-23

### Hinzugefügt
- **Setze dein eigenes Video in einen Beitrag.** Wähle Video im Editor und ziehe
  eine Datei vom Handy oder Computer hinein. Klonkt wandelt sie in etwas um, das
  jeder Browser und jede App abspielt, auch HDR vom Handy, und entfernt den
  Aufnahmeort. Speichern geht sofort: Der Beitrag geht von selbst online, sobald
  das Video fertig ist. Bricht die Verbindung ab, geht das Hochladen dort weiter.
- Ein Video in einem bezahlten Beitrag gibt es nur für alle, die den Beitrag
  lesen dürfen. Der Link dorthin funktioniert höchstens einen Tag.
- Verwaltung → Medien → Videos zeigt, wie viel Platz deine Videos belegen. Die
  Grenzen sind `VIDEO_MAX_MB` (2 GB pro Video) und `VIDEO_SITE_MB` (5 GB pro
  Site), und Klonkt lässt immer 1 GB auf der Festplatte frei. Videos liegen in
  einem Ordner `video` neben deinen Medien: Nimm ihn in deine Backups auf.

## [2.0.16] · 2026-12-23

### Sicherheit
- **Ein geplanter Beitrag folgt jetzt denselben Regeln wie einer, den du sofort
  veröffentlichst.** Zum geplanten Zeitpunkt ging ein bezahlter Beitrag mit dem
  vollen Text statt nur mit dem Teaser an die Follower, ein stiller Beitrag ging
  laut hinaus, und Hashtags fehlten.
- **Das Bearbeiten öffnet einen Beitrag nicht mehr, wenn die Patreon-Verbindung
  abgelaufen ist.** Ohne gültige Verbindung blendet der Editor "bezahlt", "nur
  für Fans" und "planen" aus, und beim Speichern galt das als abgeschaltet: Ein
  korrigierter Tippfehler machte einen bezahlten Beitrag kostenlos und
  öffentlich. Ein solcher Beitrag behält jetzt, was er hatte.

## [2.0.15] · 2026-12-23

### Sicherheit
- **Ein Beitrag für bestimmte Personen bleibt aus dem öffentlichen Outbox, auch
  nach dem Bearbeiten im Web.** Wer einen solchen Beitrag aus Shaer im
  Web-Editor öffnete und "nur für Fans" abwählte, sah die Seite geschlossen
  bleiben, aber der Text landete im öffentlichen ActivityPub-Outbox. Der folgt
  jetzt derselben Regel wie jede andere öffentliche Liste, und der Editor kann
  einen solchen Beitrag nicht mehr erweitern.

## [2.0.14] · 2026-12-23

### Sicherheit
- **Ein neues Klonkt gehört dem, der den Server betreibt, nicht dem, der es
  zuerst findet.** Wer als Erster `/auth/register` ausfüllte, wurde Eigentümer,
  und Bots achten auf neue Sites: Mehrere waren so schon übernommen, bevor der
  Eigentümer da war. Die Seite fragt jetzt nach einem Einrichtungscode. Klonkt
  zeigt ihn im Serverlog als fertigen Link und bewahrt ihn in `.setup-code`
  neben der Datenbank auf, bis das erste Konto existiert. Sites mit einem Konto
  merken nichts davon. Für unbeaufsichtigte Installationen gibt es
  `KLONKT_SETUP_CODE`. Das Installationsskript und `klonkt-add-instance.sh`
  enden mit dem Link; `klonkt-setup-link.sh` zeigt ihn erneut.

## [2.0.13] · 2026-12-22

### Behoben
- **Eine Site auf einer Emoji-Domain funktioniert auch mit Node 20.** Manche
  Emojis enthalten ein unsichtbares Verbindungszeichen, und Node 20 lehnt eine
  solche Domain als Adresse ab, die Node 24 annimmt. Auf dieser Site wurde
  jedes Formular mit "Ongeldige origin" abgelehnt (Anmelden, Posten,
  Antworten), die Live-Verbindung kam nie zustande und eine
  OpenWebAuth-Anmeldung endete in einem 500. Klonkt liest seine eigene Adresse
  jetzt selbst, wenn Node es nicht kann. Andere Server mit Node 20 erreichen
  eine solche Site weiterhin nicht; dafür brauchen sie ein neueres Node.

## [2.0.12] · 2026-12-22

### Behoben
- **Seiten fallen nicht mehr über seltsame Daten.** Ein `null` zwischen den
  Profillinks führte zu einem 500 auf der Startseite, `/links` und
  `/downloads`; ein `null` in den Medien eines fremden Beitrags tat das mit dem
  ganzen Cirkel.
- **Seltsame Formulareingaben lassen eine Anfrage nicht mehr hängen.** Eine
  Anmeldung zum Newsletter oder zur Agenda mit doppeltem (oder numerischem)
  E-Mail-Feld hing bis zum Timeout. Jede async-Route, die wirft, zeigt jetzt
  die Fehlerseite.
- **Keine Weiterleitungsschleife mehr bei `?owt[]=`.** Ein Anmeldetoken in
  Listenform leitete die Seite endlos auf sich selbst weiter.
- **Der Autorenlink im Outbox zeigt wieder auf die Site**, nicht auf eine
  `/user/…`-Seite, die es nicht mehr gibt.
- **Zeiten aus der Datenbank werden als UTC gelesen.** Auf einem Server
  außerhalb von UTC lagen der RSS-Feed, das `published`-Datum des Actors und
  der Tracks und was als ungelesen zählt ein bis zwei Stunden daneben.

### Sicherheit
- **Keine Skript-Injektion mehr über JSON in Seiten.** Ein Tracktitel,
  Beitragstitel oder fremder Anzeigename mit `</script>` konnte aus den
  Datenblöcken einer Seite ausbrechen (Embed-Player, strukturierte Daten,
  Site-Tracks, Guardian-Status).
- **Fans-only- und bezahlte Beiträge bleiben in öffentlichen Sammlungen hinter
  der Mauer.** Eine Playlist- oder Track-Sammlung übernahm Titel, Text und
  Cover eines Fans-only-Beitrags und den vollen Text eines bezahlten Beitrags
  ohne Auszug. Jetzt gibt ein Fans-only-Beitrag nichts her, ein bezahlter nur
  seinen Teaser.

Diese stammen aus dem Vergleich des Rust-Ports mit Node, wo sie bewusst
behoben waren.

## [2.0.11] · 2026-12-22

### Geändert
- **Klonkt-PAP: Letzte Aktivität zählt die App-Nutzung mit.** In der
  Instanzverwaltung zählt die letzte Aktivität eines Kontos jetzt auch, wann
  die App (Shaer, über ActivityPub C2S) das Konto zuletzt benutzt hat, nicht
  nur Moderation und Meldungen. Abmelden in der App setzt sie nicht zurück.

## [2.0.10] · 2026-12-22

### Geändert
- **Die Zeitung entscheidet selbst, welche Updates zählen.** Die Prüfung, die
  Updates überspringt, die die offene Ansicht nicht betreffen können (ein
  anderes Konto in einer gefilterten Zeitung, Beiträge ohne Ton bei Audio,
  Likes auf Beiträge außerhalb des Bildes), läuft jetzt in der Seite statt im
  Service Worker. Es funktioniert gleich, mit weniger beweglichen Teilen; zwei
  Tabs mit derselben Ansicht laden jeweils ihr eigenes Update.

## [2.0.9] · 2026-12-22

### Geändert
- **Das Dashboard aktualisiert pro Beitrag, nicht pro Bereich.** Ein neuer
  Beitrag erscheint oben in der Zeitung, ohne dass die Zeitung neu lädt. Bist
  du nach unten gescrollt, tippst du oder läuft etwas, wartet eine kleine Pille
  „N neu ↑" und fügt sie ein, wenn du darauf tippst oder zurückscrollst.
  Bearbeitete, gelikte und gelöschte Beiträge ändern sich an Ort und Stelle;
  ein Beitrag, mit dem du gerade beschäftigt bist, wartet, bis du fertig bist.
  Der Service Worker entscheidet pro Änderung, ob sie die offene Ansicht
  betreffen kann (eine auf ein Konto gefilterte Zeitung überspringt Beiträge
  anderer, der Filter Audio Beiträge ohne Ton), und lädt die Zeitung nur
  einmal für alle offenen Tabs. Nachrichten und Connect aktualisieren sich
  wie bisher selbst in der Seite.

## [2.0.8] · 2026-12-21

### Hinzugefügt
- **Bewusst mehr laden, ohne den Knopf zu suchen.** Am Ende eines Feeds laden drei
  kurze Anschläge der Leertaste (innerhalb von 800 ms) nach einer kurzen Pause
  die nächste Seite. Die Taste gedrückt zu halten oder darauf einzuhämmern
  zählt nicht, auch nicht direkt nach einem Laden. Auf einem Touchscreen ziehst du über das Ende hinaus, bis der
  Knopf aufleuchtet, und lässt los. Weiterhin kein endloses Scrollen: es lädt
  nur, wenn du es willst.

### Geändert
- **Bezahlte Beiträge: deine Patreon-Kampagne verbindest du mit einem Knopf.**
  Verwaltung → Bezahlte Beiträge fragt nur noch nach Client-ID und Secret deines
  Patreon-Clients, dazu einem Standardbetrag. „Mit Patreon verbinden“ schickt
  dich einmal zu Patreon; das Creator-Token, deine Kampagne und ihre öffentliche
  Seite kommen von selbst zurück, die Kampagnen-ID und die zwei Tokens musst du
  nicht mehr abtippen. Bestehende Verbindungen funktionieren weiter. Speicherst
  du eine andere Client-ID, vergessen wir das alte Token: verbinde danach neu.

## [2.0.7] · 2026-12-18

### Behoben
- **Annehmen und Ablehnen funktioniert in der App.** Eine Folgeanfrage aus Shaer zu
  beantworten schlug immer fehl: der Server kannte dort nur Adoptionen, also
  blieb die Anfrage offen. Nur die Webseite funktionierte. Die App, das Web und
  die Antwort eines Guardians von einem anderen Server laufen jetzt durch
  denselben Code, in beide Richtungen.
- **Ein Guardian sieht, wem sein Kind folgen möchte.** Lebten beide auf demselben
  Server, erreichte diese Anfrage die App des Guardians nie, und das Kind wartete
  weiter. Ein Ja von einem Guardian auf einem anderen Server kam an, wurde aber
  nicht gelesen.
- **Ein Guardian sieht, wie es um eine Folgeanfrage steht.** Leben ein Kind und
  seine Guardians auf demselben Server, zeigte die App "0 of 0 guardians
  approved" und bot die Knöpfe auch dem an, der schon geantwortet hatte. Jetzt
  bekommt sie die echte Zählung, wie viele nötig sind und ob du schon
  abgestimmt hast.

## [2.0.6] · 2026-12-18

### Behoben
- **Ein Update erreicht auch den Player.** Der Audioplayer und die Stylesheets
  wurden unter einer handgepflegten Versionsnummer ein Jahr lang zwischengespeichert,
  daher lief nach 2.0.5 bei wiederkehrenden Besuchern noch der alte Player: die
  Kassette zeigte 41:01, der Zähler zählte pro Titel. Jede URL eines Skripts,
  Stylesheets oder Moduls trägt jetzt einen Hash des Inhalts: nur eine Datei,
  die sich wirklich geändert hat, bekommt eine neue URL, sodass ein Update
  Besucher nicht mehr alles neu laden lässt.

## [2.0.5] · 2026-12-18

### Geändert
- **Die Guardian-Seite ist für mehr als eine betreute Person gemacht.** Ein neues
  Layout zeigt alle, für die du sorgst, nebeneinander, und das Rettungsring-Logo
  steht für sich.

### Behoben
- **Ein Mixtape ist wieder eine Kassette.** Seit dem 9. Dezember behandelte der
  Web-Player es als Playlist: Titel zum Auswählen und eine Leiste nur für den
  laufenden Titel. Jetzt laufen Leiste und Zähler wieder über das ganze Band,
  ein Klick auf die Leiste spult an diese Stelle, auch drei Titel weiter, und
  die Liste auf der Kassette, im Player und im Hub ist zum Lesen da, nicht zum
  Auswählen. Zurück- und Vorspulen bleiben der Weg, sich zu bewegen.

### Sicherheit
- **Ein Foto verrät nicht mehr, wo es aufgenommen wurde.** Ein Telefon
  schreibt den Ort in ein Foto, oft auf wenige Meter genau, und alles unter
  /media ist öffentlich. Jeder Upload verliert jetzt alles neben Bild und Ton,
  bevor er gespeichert wird: Ort, Kamera, Kommentare. Nichts wird neu kodiert;
  ein Foto behält seine Ausrichtung und seine Farben, ein Film oder eine
  Aufnahme Titel, Interpret und Cover. Eine Datei, die sich nicht lesen lässt,
  wird abgelehnt statt unverändert gespeichert. Für bereits Hochgeladenes findet
  `scripts/strip-media-places.mjs` die Dateien mit einem Ort und bereinigt nur
  diese.

## [2.0.4] · 2026-12-17

### Behoben
- **Eine private Nachricht lässt sich melden.** Aus Shaer heraus schlug das
  immer fehl, weil Klonkt eine Nachricht an eine einzelne Person für unlesbar
  hielt, auch für diese Person. Jetzt kann sie melden, wer sie bekommen hat. Ist
  der Absender auf demselben Server, bekommen die Moderatoren den Text dieser
  einen Nachricht und sonst nichts aus der Unterhaltung; andernfalls geht die
  Meldung an den Server des Absenders.

## [2.0.3] · 2026-12-17

### Hinzugefügt
- **Klonkt-PAP: Mitglieder können ihr eigenes Konto löschen.** Unter Konto oder
  aus Shaer heraus. Das Konto wird sofort geschlossen und nach 14 Tagen
  gelöscht; bis dahin kannst du alles herunterladen, umziehen, es dir anders
  überlegen oder es sofort löschen lassen. Dein Benutzername bleibt reserviert,
  damit niemand deine Adresse übernimmt. Ein Kind fragt zuerst seine Guardians,
  und die bekommen dafür eine eigene Freigabe.
- **Klonkt-PAP: Nimm alles mit.** Zwei Downloads für jedes Mitglied: deine
  Beiträge und Medien, die ein anderes Klonkt importieren kann, und deine
  übrigen Daten, mit deinen Unterhaltungen von beiden Seiten als lesbarer Text.

### Geändert
- **Eine Unterhaltung bleibt ganz, wenn jemand geht.** Sie gehört allen, die
  daran teilnehmen: Du kannst sie beenden, aber nicht für andere ungeschehen
  machen. Löscht jemand sein Konto, behältst du die privaten Nachrichten an
  dich, mit den Fotos, wenn die Person auf demselben Server war. Ein Server mit
  so einer Unterhaltung wird gebeten, den Rest zu löschen, nicht aber die
  Unterhaltung.

### Behoben
- **Ein anderswo gelöschtes Konto verschwindet jetzt auch hier.** Klonkt
  ignorierte diese Nachricht, sodass Beiträge, Antworten und Likes stehen
  blieben. Der letzte Guardian eines Kindes bleibt eingetragen, damit die
  Grenzen des Kindes nicht wegfallen.
- **Die Aktivitätsliste für Administratoren zeigt wieder Namen** statt interner
  Nummern.
- **Einen Boost zurücknehmen funktioniert jetzt auch bei Mastodon.** Mastodon
  entfernt einen Boost nur, wenn die Rücknahme dieselbe ID nennt, und Klonkt
  schickte jedes Mal eine neue. Boosts von vor dieser Version bleiben dort
  stehen. Nimmt jemand, dem du folgst, einen Boost zurück, verschwindet der
  Beitrag jetzt auch aus deinem Feed.

## [2.0.2] · 2026-12-16

### Geändert
- **Eine App kann bearbeiten, wen eine Antwort erwähnt.** In Shaer kannst du
  jetzt Personen zu den Erwähnungen einer Antwort hinzufügen und daraus
  entfernen. Klonkt beachtet eine leere Liste (niemand wird erwähnt, auch nicht
  der Autor), verlinkt jeden mit seiner Profilseite und verwendet den Namen, den
  er führt, statt der Nummer in seiner Adresse. Nennst du in einer privaten
  Antwort jemanden im Text, wird das dort ein Link und steht nicht noch einmal
  am Anfang.
- **Du kannst nach dem Senden noch ändern, wen eine Antwort erwähnt.** Wenn du
  eine Antwort bearbeitest, siehst du jetzt, wer darin erwähnt wird, in Klonkt
  und in Shaer, und kannst Personen entfernen oder hinzufügen. Wer dazukommt,
  bekommt sie als neue Antwort; wer sie schon hatte, bekommt die Bearbeitung.
  Eine private Nachricht behält ihre Empfänger.
- **Deine eigene Änderung steht sofort im Thread,** statt erst nach bis zu zwei
  Minuten.

### Behoben
- **Eine Antwort löschen oder bearbeiten erreicht alle, die sie bekamen.**
  Waren mehrere Personen erwähnt, erfuhr es nur die erste: Von einer privaten
  Nachricht an drei Personen behielten zwei, was du gelöscht hattest. Klonkt
  merkt sich jetzt, wohin eine Antwort ging. Die Löschung einer privaten
  Nachricht geht auch nicht mehr an deine Follower.
- **Eine empfangene Nachricht folgt ihrem Absender.** Bearbeitet oder löscht
  jemand eine Nachricht an dich, ändert sie sich oder verschwindet sie jetzt
  auch in deinen Nachrichten. Der Hilferuf eines Kindes bleibt beim Guardian,
  auch wenn er gelöscht wird.
- **Auf einem gemeinsamen Server erreicht eine Antwort die anderen dort.** Auf
  einem Klonkt mit mehreren Personen kam eine Antwort an Freunde oder
  öffentlich nie bei jemandem auf demselben Server an, eine Erwähnung auch
  nicht. Unter dem Beitrag stand sie, als hätte der Autor des Beitrags sie
  geschrieben. Beides funktioniert jetzt wie zwischen Servern.

### Sicherheit
- **Eine Antwort an Freunde, die niemanden erwähnt, bleibt bei Freunden.**
  Hattest du alle aus der Leiste mit Erwähnungen entfernt, ging die Antwort an
  die Öffentlichkeit statt an deine Follower.
- **Auch innerhalb eines Servers wird signiert und geprüft.** Zwischen zwei
  Konten auf demselben Server glaubte Klonkt dem Absender aufs Wort. Jetzt
  entfällt nur das Netzwerk: Der Empfänger prüft die Signatur wie immer.
- **Seiten auf einem Server sind voneinander abgeschlossen.** Mit der neuen
  systemd-Unit sieht eine Seite nur ihre eigenen Daten, nicht die Datenbank oder
  `.env` einer anderen. Neue Installationen geben dem Code einen eigenen
  Benutzer, `klonkt-deploy`: Eine Seite kann ihren Code lesen, aber nicht
  ändern, und `klonkt-update` führt git und npm als Eigentümer des Codes aus
  statt als root. Siehe `deploy/MULTI-INSTANCE.md`.

## [2.0.1] · 2026-12-14

### Hinzugefügt
- **Ähnliche Beiträge aus deinem Cirkel.** Die drei ähnlichen Beiträge unter
  einem Beitrag kommen jetzt aus deiner eigenen Seite und deinem Cirkel
  zusammen: was ein Tag teilt, steht vorne, egal von wem, und was zeitlich nah
  liegt, füllt auf, abwechselnd eigene und aus dem Cirkel, sodass jeder Beitrag
  seine eigene Auswahl bekommt. Es erscheint nur, was auch auf der
  öffentlichen Cirkel-Seite stehen darf. Eine Cirkel-Karte nennt ihre Quelle und
  öffnet den ursprünglichen Beitrag; hinter einer Inhaltswarnung steht die
  Warnung, nicht der Text.

### Geändert
- **Nachrichten öffnen sich als Chat.** Ein Gespräch im Dashboard öffnet sich
  als Chat; die eigene Seite liest von alt nach neu und bleibt nach einer
  Antwort offen, und die Knöpfe in der Chatleiste haben wieder Platz.
- **Hub:** Der Kopf des Mediaplayers und der Titel eines Beitrags stehen in der
  Mitte.
- **Zeitung:** Ein bearbeiteter Beitrag bekommt die Karte seines neuen Links.
- **Der Schlüssel eines Absenders wird gemerkt.** Klonkt holte bei jeder
  eingehenden Aktivität den öffentlichen Schlüssel des Absenders erneut, oft
  als signierte Anfrage. Jetzt behält es Schlüssel 12 Stunden (bis zu 2.000
  Absender) und holt sie nur neu, wenn eine Signatur nicht mehr passt,
  höchstens einmal pro Minute und Absender. Ein Absender, der sein eigenes
  Konto aktualisiert, löscht oder umzieht, wird sofort vergessen.

### Entfernt
- **Die Ward-PWA (`/ward`).** Sie ist aus main entfernt. Der Ward-Modus und die
  Guardian-PWA bleiben.

### Behoben
- **Die Lautstärkeregelung ist zurück** im Player.
- **Vorschaubilder** starten kein ffmpeg mehr für einen Ordner oder ein SVG.
- **`klonkt-update`** prüft die neu installierten Pakete streng, bevor es
  Klonkt neu startet.
- **„Bist du sicher?" wird vor dem Umzug einer Seite wieder gefragt.** Die
  Frage war ein Inline-Skript, das die Content Security Policy blockiert, also
  ging das Formular ohne Nachfrage ab. Es nutzt jetzt dieselbe Bestätigung wie
  die anderen Formulare.
- **Das Stylesheet des Antwort-Editors trägt eine Version,** sodass ein
  wiederkehrender Besucher nach einem Update das neue bekommt statt einer
  Kopie, die bis zu einem Jahr im Cache liegen kann.

### Sicherheit
- **Ein neues Passwort meldet überall sonst ab.** Wer sein Passwort
  zurücksetzte oder unter Konto änderte, blieb in allen bestehenden Sitzungen
  angemeldet. Dabei setzt man es meist zurück, weil man glaubt, dass jemand
  anderes drin ist, und der blieb drin. Jetzt meldet ein Zurücksetzen alle
  Sitzungen und verknüpften Apps wie Shaer ab; eine Änderung meldet alle ab
  außer der, mit der du sie vornimmst. Der Notfallweg `npm run reset-admin`
  macht dasselbe. Apps bitten dich, dich neu anzumelden.
- **Unsere Signatur geht nur dorthin, wo sie verlangt wird.** Leitet ein
  anderer Server eine Antwort in einem deiner Threads weiter, holt Klonkt das
  Original, um es zu prüfen. Diese Adresse wählt ein Fremder, und Klonkt
  versuchte es nach jedem Fehlschlag signiert erneut: So konnte jeder es mit
  dem Namen deiner Seite bei jedem Server anklopfen lassen. Jetzt signiert es
  nur, wenn der andere Server danach fragt (401 oder 403), prüft, dass das
  Zurückgegebene wirklich eine Antwort an dich ist, und begrenzt, wie viele
  solcher Abrufe ein weiterleitender Server pro Zielserver auslösen kann.
  Dieselbe 401/403-Regel gilt beim Abrufen des Schlüssels eines Absenders.
  Eine Weiterleitung zu einem anderen Host nimmt die Signatur nicht mehr mit.
- **Ein Passwort-Reset verrät nicht mehr, wer ein Konto hat.** Die Seite
  sagte schon für jede Adresse dasselbe, wartete bei einer bekannten Adresse
  aber erst auf den Mailserver, und das war an der Antwortzeit abzulesen. Die
  Mail geht jetzt nach der Seite hinaus. Das Reset-Formular selbst erlaubt
  jetzt zehn Versuche pro 15 Minuten.
- **Aktualisierte Abhängigkeiten.** sanitize-html 2.18.2 (mehrere Wege, HTML am
  Filter vorbeizuschmuggeln), proxy-addr 2.0.8 (eine fälschbare Client-Adresse
  hinter einem Proxy), nodemailer 10.6.7, express 4.22.3, body-parser 1.20.9
  und qs 6.16.3 (Denial of Service), plus kleinere Korrekturen tiefer im Baum.
  Nodemailer 10 braucht Node.js 20 oder neuer, was Klonkt ohnehin verlangte.
  Noch offen: uuid, dessen Meldung v3, v5 und v6 betrifft; Klonkt nutzt nur v4.
- **Zwei Abrufe gelangen nicht mehr ins Innere des Servers.** Ein Boost von
  jemandem, dem du folgst, und das Folgen einer Seite nur über ihre Domain
  riefen ihre URL ohne die Prüfung ab, die jeder andere Abruf hat. Wem du
  folgtest, konnte eine interne Adresse boosten (oder eine öffentliche, die
  nach innen weiterleitet) und den Server sie abrufen lassen; auf einem
  gemeinsamen Klonkt konnte jedes Konto interne Adressen abtasten, indem es
  einer Domain folgte, die nach innen zeigt. Beide verweigern jetzt interne
  Adressen, bei jedem Schritt.
- **Ein gemeinsames Klonkt signiert nur im Namen des Nutzers, um den es
  geht.** Muss Klonkt einen Abruf signieren, um den niemand gebeten hat (den
  Schlüssel eines Absenders, eine weitergeleitete Antwort, einen Boost, eine
  Wiederherstellung), signierte ein gemeinsames Klonkt als seine erste Seite:
  der Name eines echten Nutzers, und bei Authorized Fetch dessen Rechte, unter
  Anfragen, die er nie gestellt hat. Jetzt signiert es als der Nutzer, um den
  es geht: ein lokaler Follower des Absenders, der Eigentümer des Angefragten,
  der Nutzer, den eine Aktivität nennt, der Follower, für den ein Boost ist.
  Gibt es keinen, signiert es nicht. Was signiert zurückkommt, zählt nur, wenn
  dieser Nutzer es sehen darf, und dann genau so, als wäre es ihm zugestellt
  worden; so bekommt eine verpasste direkte Antwort doch ihre zweite Chance.
  Ein Klonkt mit einem Eigentümer signiert, wenn sonst niemand passt, weiterhin
  als dieser Eigentümer. Boosts von Beiträgen hinter Authorized Fetch kommen
  jetzt auch an.
- **Eine Wache darüber, wessen Name unter einer Signatur steht.** Jede
  Web-Anfrage, jedes App-Token, jeder eigene Posteingang und jede
  Hintergrundaufgabe hält jetzt fest, für welchen Nutzer sie handelt, und ein
  signierter Abruf als jemand anderes wird im Log gemeldet
  (`[AP] bewaking: …`). Vorerst nur melden; mit `KLONKT_SIGNER_GUARD=enforce`
  wird eine solche Signatur verweigert (der Abruf geht dann unsigniert), mit
  `off` ist die Prüfung aus.
- **Ein Archiv kann nicht mehr größer entpacken, als der Server verkraftet.**
  Der Import eines Seitenarchivs entpackte jeden Eintrag vollständig, ohne
  Grenze. Ein Zip von ein paar hundert Kilobyte kann zu Gigabytes anwachsen,
  ein schlechtes Archiv konnte den Server also lahmlegen. Entpackt darf ein
  Archiv jetzt höchstens 1 GB groß sein, 512 MB pro Datei, mit höchstens
  20.000 Dateien. Ein Archiv, das behauptet, kleiner zu sein, als es ist, wird
  beim Entpacken gestoppt. Andere Kompression als „gespeichert" und Deflate
  wird abgelehnt, statt als rohe Bytes gelesen zu werden.
- **Deine privaten Sammlungen gelten nicht mehr als öffentlich cachebar.**
  ActivityPub-Antworten standen standardmäßig auf „öffentlich, darf zwei
  Minuten gespeichert werden", auch dein Posteingang, deine Nachrichten, Likes
  und Blockierungen, wenn eine App wie Shaer sie mit deinem Token abfragte. Ein
  Browser oder der Cache der App konnte deine Direktnachrichten so speichern,
  als wären sie öffentlich. Eine Anfrage mit Token bekommt jetzt eine private
  Antwort, die nicht gespeichert wird, und jede ActivityPub-Antwort sagt dazu,
  dass sie vom Token abhängt.

## [2.0.0] · 2026-12-09

### Hinzugefügt
- **Die Ward-PWA (`/ward`): das Sicherheitsnetz von Shaer im Browser.** Für
  Wards, die die App nicht installieren können oder wollen: wer über dich wacht,
  ob dieses Sicherheitsnetz intakt ist (fehlerhaft ist orange, unerreichbar ist
  grau, in Ordnung bleibt still) und was bei deinen Guardians wartet. Ein breiter
  Hilfe-Button und ein verschiebbarer Rettungsring schicken eine Direktnachricht
  an alle Guardians, samt dem echten Beitrag, auf den du ihn fallen lässt. Der
  Feed zeigt Beiträge genau wie die Zeitung; der Editor nimmt Foto, Audio und
  Video und geht durch dieselbe Compose-Schranke wie die App, sodass ein
  geschützter Ward im Browser nicht an seinen Guardians vorbeikommt. Ein
  dauerhafter Mini-Player hält die Musik bei jeder Aktualisierung am Laufen, acht
  Shaer-Themenfarben färben die App, und die Karten stehen in einem hellen,
  lückenlosen Masonry-Raster.
- **Der Avatar-Himmel hinter den Karten.** Wechsle von den Karten zu einem
  lebendigen Himmel aller, mit denen du schreibst: Neuere Gespräche schweben
  näher an der Mitte. Tippe auf ein Gesicht, um das Gespräch über dem Himmel zu
  öffnen, ziehe die Winkehand auf ein Gesicht für eine schnelle Antwort oder ein
  Winken, und starte mit dem (+) in der Mitte ein Gespräch mit allen, mit denen du
  verbunden bist. Verschieben, Pinch-Zoom, Zoom mit Mausrad und Tastatur; ein
  Doppeltipp auf eine leere Stelle holt alle wieder ins Bild. Neu gestaltet im
  Shaer-Stil mit Milchglaskarten.
- **My Activity.** Eine neue Seite im Profilmenü mit allem, was du geboostet,
  geliked, beantwortet, veröffentlicht, abonniert und blockiert hast — mit Tabs,
  Suche und Boosts und Likes, die sich mit einem Klick zurücknehmen lassen.
- **Layout-Themes, gewählt von der Verwaltung.** Ein Layout ist jetzt ein Paket
  (`src/themes/<id>/theme.json` samt Stylesheet), gebaut auf einem
  Markup-Vertrag, und die Seitenleiste ist das erste eingebaute Theme; sie
  funktioniert auch auf den Hub- und Fediverse-Dashboards. Die Verwaltung wählt
  es in den Website-Einstellungen. Besucher wechseln das Layout nicht mehr
  selbst, und `?layout=` ist nur noch eine Vorschau für alle, die die Website
  verwalten. Die Verwaltung behält immer den normalen Kopf, damit ein kaputtes
  Theme dich nie von der Einstellung aussperrt, mit der du es abschaltest. Der
  Actor nennt das gewählte Theme als `shaer:theme`.
- **Fediverse-Medien im gemeinsamen Mediaplayer.** Audio, Mixtapes, Videos und
  Embeds aus der Zeitung laufen im selben dauerhaften Mediaplayer wie Hub- und
  eigene Medien, und Audio anderer Klonkts erscheint als Hub-Trackliste.
- **Suche im Hub-Feed.** Der Hub-Feed hat eine eigene Suchleiste; die Suche in
  der Kopfleiste ist auf den Dashboards ausgeblendet.
- **Threads, Likes und Antworten nur für Freunde über ActivityPub (für
  Shaer).** Replies-Sammlungen gehen jetzt Ebene für Ebene, und eine Antwort hat
  ihre eigene Sammlung. `/ap/users/:slug/chain?object=…` läuft eine
  Antwortkette auf dem Server nach oben, signiert, sodass jede Quelle selbst
  entscheidet, ob sie dieser Leserin oder diesem Leser antwortet. Signierte
  Anfragen auf die Antworten einer Note erhalten die Antworten nur für Freunde,
  die sie lesen dürfen. Die Eigentümerin oder der Eigentümer erhält eine
  `/liked`-Sammlung (AP §5.5) mit gelikten Beiträgen, Antworten und Nachrichten,
  und Gesprächsabrufe tragen `shaer:liked`, sodass ein Like auf eine Nachricht
  in der App ein Neuladen übersteht.

### Geändert
- **Die Fortschrittsleiste der Kassette folgt dem aktuellen Titel.** Statt einer
  durchgehenden Zeitleiste für das ganze Mixtape zeigt die Leiste den laufenden
  Titel und springt von selbst zum nächsten, auf Desktop und Mobil. Titel lassen
  sich direkt im Mixtape wählen, und die Bandwickel laufen mit.
- **Boosts heißt jetzt My Activity, und Connect ist aus dem Profilmenü auf dem
  Desktop verschwunden.** Die Dashboards führen dich bereits zu Connect.
- **Weniger leerer Raum.** Engere Abstände in allen Layouts, seitlicher Abstand
  in der Zeitung, und Feed-Bilder nur mit Cover auf Mobil in voller Breite und auf
  dem Desktop in halber Breite.

### Behoben
- **Avatare im Ward-Himmel und auf My Activity.** Der Himmel lud Avatare mit
  einer CORS-Anfrage, die Klonkt-Server nicht beantworten, sodass nur
  Anfangsbuchstaben zu sehen waren; jetzt lädt er sie über die Website selbst. My
  Activity fragte nach einer Vorschaugröße, die der Server nicht erzeugt.
- **Boosts erscheinen im Cirkel-Feed zu dem Zeitpunkt, an dem du geboostet
  hast**, und das Zurücknehmen eines Boosts oder Likes aus der Zeitung
  funktioniert.
- **Hub-Titel geben ihre Länge an den Player weiter**, sodass ein 41-minütiges
  Tape nicht mehr 6:10 anzeigt.
- **Mixtapes übernehmen nicht mehr den Titelkontext von Alben und Playlists**,
  und die Liste der zuletzt im Hub gespielten Titel vermischt sich nicht mehr mit
  Alben mit mehreren Titeln.
- **Kassette und Mediaplayer verfeinert.** Keine ruckelnden Wickel mehr beim
  Titelwechsel; die Auswahl in der Warteschlange im mobilen Vollbild, Spulen und
  Bandwickel auf iOS und das Loslassen beim Spulen funktionieren; YouTube lädt
  zuverlässig; Video folgt dem Wischen des mobilen Panels; die Warteschlange wird
  nicht mehr vertikal abgeschnitten; und langer Text läuft nicht mehr über.
- **Die Neustartwarnung in der MOTD erscheint nur, wenn der laufende Code
  wirklich älter ist**, nicht nach einem Pull, der nur Skripte, Dokumentation
  oder Tests betraf.
- **Der Umschlag auf dem Neue-Nachricht-Button** im Nachrichten-Panel ist
  größer.

## [1.8.0] · 2026-12-08

### Hinzugefügt
- **Mixtape als eigener Beitragstyp mit echtem 4-Tasten-Kassettendeck.** Ein
  Mixtape ist jetzt ein vollwertiger Beitragstyp im Editor und über ActivityPub
  — eine durchgehende Kassette statt einzelner Titelknöpfe. Die Kassette bietet
  drehende Spulen, mitwachsende Bandwickel, ein sauber skaliertes Etikett und
  ein 3D-Kassettendeck mit 4 Tasten (**Zurückspulen**, einrastendes **Play**,
  **Stop** mit Positions-Erhalt und automatischem Lösen von Play sowie
  **Vorspulen** per Gedrückthalten). In MSE-Browsern werden alle Titel in eine
  einzige durchgehende Zeitleiste verkettet.
- **Eigenes Klonkt Hub (`/hub`) und 4-Spalten-Fediverse-Dashboard.** Hub und
  Fediverse erhalten getrennte, größenverstellbare Desktop-Dashboards: 4
  Spalten im Fediverse (Connect, Zeitung, Mediaplayer, Nachrichten) und ein
  3-Spalten-Hub (Klonkts-Kanalverzeichnis, Hub-Feed mit kompakter Überschrift
  und goldenem Verifiziert-Siegel sowie gemeinsamer Mediaplayer mit *Zuletzt im
  Hub* und *Von dir gespielt* inkl. Wiedergabezählern). Mobil gibt es 4 Tabs
  (*Connect | Zeitung | Hub | Nachrichten*) und einen Vollbild-Player mit
  Kassette, 16:9-Video und Verlaufstabs.
- **Ein dauerhafter Mediaplayer mit PiP und Einzelbeitragssprung.** Lokales
  Audio, Hub-Audio, Mixtapes, Videos und Embeds (YouTube, SoundCloud, Spotify,
  Vimeo, PeerTube, Apple Music, Tidal, Deezer) laufen über einen gemeinsamen
  `pcmsAudioPlayer`, docken im Hub-/Fediverse-Player an und wechseln beim
  Navigieren in Picture-in-Picture. Ein Klick auf den Titel in der unteren
  Desktop-Leiste öffnet direkt den einzelnen Hub-Beitrag (`/hub?post=...`) samt
  **Zurück zu allen Klonkts** und **Zurück zu diesem Nutzer**.
- **Klonkt-Hub-Onboarding, Live-Statusdialog und Abmeldung.** Über das
  Statusfenster lässt sich ein Klonkt beim Hub anmelden, der Sync-Status live
  verfolgen und die Verbindung bei Bedarf sauber trennen.
- **Überarbeitete Kopfnavigation mit standardmäßiger „Über das Fediverse
  folgen“-Schaltfläche.** Einheitliche Milchglas-Kopfzeile mit
  Benachrichtigungsglocke, Sprachauswahl, Hub-/Fediverse-Schnellzugriff und
  standardmäßiger **Über das Fediverse folgen**-Schaltfläche im Header zum
  direkten Eingeben des eigenen Servers.
- **Emoji Stories, vereinte Suche und Fediverse-Moderation.** Emoji Stories
  lassen sich bearbeiten, duplizieren und tragen Quellenangaben; die vereinte
  Suche löst auch `@name@server`-Profile und Fediverse-Beiträge auf; Blockieren
  und Entfernen von Followern senden nun `Block`/`Undo(Block)` und
  `Reject(Follow)`.
- **PAP-Verwaltung und `reset-user`-CLI.** PAP-Meldungen und Audit-Regeln
  erscheinen als Karten; `npm run reset-user` setzt das Passwort eines
  bestimmten Kontos pro Instanz zurück.

### Behoben
- **Beitragsbilder und Lightbox in Hub und Fediverse.** Zusätzliche Bilder im
  Beitrags-HTML werden in Hub- und Fediverse-Feeds vollständig angezeigt und
  öffnen im Hub per Klick in der Foto-Lightbox.
- **Selbstheilung v23 repariert ältere Mixtapes.** Ältere Timeline-Einträge ohne
  Mixtape-Wrapper werden automatisch wiederhergestellt, auch außerhalb der
  neuesten 200 Zeilen.
- **Feinschliff bei Player und Dashboard.** Topnav-Menüs bleiben nun immer über
  angedockten und PiP-Videos im Mediaplayer; doppelte YouTube-Steuerelemente am
  Desktop sind ausgeblendet; mobil erscheint ein Hinweis zur fehlenden
  Hintergrundwiedergabe bei Embeds; die Hub-Trennungsbestätigung beachtet
  `[hidden]`; Ansichts- und Scrollzustand bleiben beim Wechseln erhalten.
- **Leseansicht ohne Lenis und automatische JS-Syntaxprüfung.** Die Leseansicht
  nutzt natives Scrollen ohne Lenis; Client-JS-Syntax und Cache-Busting werden
  automatisch getestet.

## [1.7.2] · 2026-08-21

### Behoben
- **Das SEO-&-Social-Panel konnte nichts speichern.** Zwei Zeilen der
  MusicBrainz-Verknüpfung standen innerhalb der SQL-Zeichenkette; vier
  Route-Tests sichern das Speichern jetzt ab.

## [1.7.1] · 2026-08-21

### Behoben
- **Admin-Passwort zurücksetzen funktioniert auch bei Multi-Instanz-Setups.**
  Mit `npm run reset-admin -- --instance <slug>` wird
  `/var/lib/klonkt/<slug>/.env` geladen; fehlende Datenbanken werden nie still
  neu angelegt.

## [1.7.0] · 2026-08-21

### Hinzugefügt
- **Deine Musik reist als Musik, nicht als Verweis darauf.** Ein Track ging als
  Notiz mit angehängter Datei über die Leitung, ein fremder Server sah also Text
  mit Anhang und nichts, was sagte: „das ist eine Veröffentlichung dieser
  Künstlerin oder dieses Künstlers“. Tracks sind jetzt vollwertige Audio-Objekte,
  ein Album ist ein eigenes Objekt auf der Leitung, und der Outbox trägt die
  Diskografie mit. Playlists föderieren als ActivityPub-Sammlungen und sind als
  solche auffindbar. Die Formen folgen dem, was Funkwhale bereits spricht, damit
  eine Klonkt-Veröffentlichung in einer Funkwhale-Bibliothek landet, statt
  verworfen zu werden.
- **Der Beitrag ist die Veröffentlichung.** Einzelne Tracks in einem Beitrag
  werden zu einer Sammlung, Veröffentlichungsdatum und MusicBrainz-Release-ID
  reisen mit, und die Hashtags werden aus dem Rohtext gelesen statt aus der
  gesetzten Fassung — deshalb kamen sie vorher als Unsinn an, oder gar nicht.
- **Beanspruche dich selbst in MusicBrainz.** Unter Verwaltung → Audio kannst du
  dich suchen und bestätigen, dass du das bist. Die Verknüpfung geht als
  `schema:sameAs` auf die Leitung, sodass andere Server dein Klonkt mit der
  Künstlerin oder dem Künstler verbinden können, die oder der du anderswo längst
  bist.
- **Die ganze Seite als Musikkanal.** `/tracks.xml` veröffentlicht alles, was du
  herausgebracht hast, als einen Feed — für Player, die RSS sprechen und kein
  ActivityPub.
- **Zieh mit deinem Konto um und nimm alles mit (FEP-1580).** Deine Beiträge,
  deine Audios, die Cover, die Playlists und die GUIDs ziehen mit, deine
  Folgeliste reist als CSV zum Hochladen oder Einfügen, und die Guardianship zieht
  vor dem Folgen um — in der anderen Reihenfolge stand ein Ward kurz ohne
  Aufsicht da. Ein umgezogenes Konto verriegelt die ausgehende Seite, damit von
  einer Adresse, die du nicht mehr nutzt, nichts Neues mehr abgeht. Das steht
  jetzt auf einer Seite, in Schritten, statt verstreut.
- **Eine Leseansicht, neben Zeitleiste und Raster.** Ein Beitrag füllt den
  Bildschirm, die Nachbarn stehen links und rechts bereit, und das Scrollen
  rastet am oberen Rand des nächsten Beitrags ein. Jede Seite entscheidet selbst:
  Lesen, Zeitleiste, oder Zeitleiste am Rechner und Lesen am Telefon.
- **Gäste melden sich mit dem Konto an, das sie schon haben (OpenWebAuth).** Ein
  Fan meldet sich über sein eigenes Klonkt an und wird hier Follower, nicht noch
  ein Kontoinhaber mit noch einem Passwort. Zwei Klonkts können einander
  anmelden, das funktioniert also in beide Richtungen.
- **Acht Guardianship-Tore, die wirklich schalten.** Das Torpanel ist ein
  Cockpit: jedes Tor sichtbar, jeder Chip trägt seinen eigenen Stand, und die
  Apps wissen vorab, was zu ist. Antworten ist ein eigenes Tor, Folgeanfragen
  werden bei mehreren Guardians per Mehrheit entschieden, ein Ward kann selbst
  eine Frage stellen, und ein Logbuch bewahrt, warum eine Entscheidung fiel.
- **Follower zuerst genehmigen, wenn du magst.** Eine Folgeanfrage wartet auf
  dein Ja, und bis dahin sieht die anfragende Person nichts von deinen Beiträgen.
- **Jede Sammlung paginiert.** Der Outbox liefert jetzt `first` und `last` und
  blättert wirklich durch seine Seiten. Funkwhale wies ihn ohne diese beiden
  rundweg ab — eine Sammlung ohne Paginierung war also kein Schönheitsfehler,
  sondern eine verschlossene Tür.
- **Gespräche wissen, was du gelesen hast.** Ungelesen zählt pro Gespräch, eine
  Lesung ist ein Ereignis statt einer Vermutung, und eine wartende Lesung
  antwortet mit der Differenz — kein Abholen einer ganzen Liste mehr, um eine
  neue Zeile zu finden.
- **Apple-Music- und YouTube-Playlists betten sauber ein**, mit derselben
  Auswertung wie im Hub und einer Höhe, die zu dem passt, was du tatsächlich
  eingebettet hast.
- **Nachrichten ist eine einzige Gesprächsansicht.** Nachrichten, Gespräche und
  Gesendet waren drei getrennte Filter, wodurch ein Austausch auseinanderfiel:
  was du gesendet hast, stand unter Gesendet, was zurückkam unter einem der
  beiden anderen, und um einem Verlauf zu folgen, musstest du hin und her
  wechseln. Es ist jetzt eine Gesprächsansicht, in der Gesendetes und
  Empfangenes im selben Verlauf stehen, das Älteste oben, mit deinen eigenen
  Beiträgen markiert. Vier Filter bleiben: Alle, Gespräche, Aktivität und
  Moderation.
- **Ein Gespräch sagt, worum es geht.** Hängt ein Verlauf an einem deiner
  Beiträge, verlinkt die Kopfzeile darauf. Ohne diesen Zusammenhang lässt sich
  eine Antwort in einer Liste nicht einordnen. Verläufe ohne Beitrag laufen
  stattdessen pro Person.
- **Beiträge in Nachrichten sehen aus wie Beiträge.** Formatierung, Bilder,
  Audio, Video, Zitatkarten und Link-Vorschauen werden jetzt genauso dargestellt
  wie in den Nachrichten der Zeitung — auch bei dem, was du selbst gesendet hast:
  ein von dir angehängtes Foto kam auf dem eigenen Bildschirm als nackter Text
  an, während alle anderen das Bild sahen.
- **Die Guardian-App zeigt Beiträge deines Wards vollständig.** Dieselbe Lücke
  steckte in der Guardian-Ansicht: ein Beitrag deines Wards kam ohne Medien,
  Zitatkarte oder Emoji an — genau der Beitrag, den ein Guardian beurteilen
  können muss. Eine Inhaltswarnung bleibt dort wie bisher eingeklappt.
- **Aus einem Gespräch heraus antworten.** Unter einem Verlauf steht ein eigenes
  Antwortfeld, der reichhaltige Editor mit Formatierung, Medien und Sprachwahl.
  Winken bleibt eine eigene Schaltfläche daneben: ein Winken ist ein Zeichen,
  keine Antwort.

### Behoben
- **Der Verlauf unter einem fremden Beitrag wird über deinen eigenen Server
  geholt und nie gespeichert.** Antworten, Like- und Boost-Status und die
  FEP-9098-Emoji kommen jetzt mit, und die nächste Seite wird ebenfalls gelesen —
  vorher brach ein langer Verlauf auf halber Strecke ab.
- **Die Ratenbegrenzung zählte die ganze Seite statt der aufrufenden Stelle**,
  sodass eine viel besuchte Seite allen 429er gab. Dazu gehört: ob du einem Proxy
  traust, hängt davon ab, wo du läufst, nicht davon, ob du in Entwicklung oder
  Produktion bist.
- **Eine mitlaufende Uhr in der Antwort machte aus dem langen Poll eine
  Schleife.** Die Antwort änderte sich jede Sekunde, also wartete er nie — er kam
  nur immer wieder zurück.
- **Der Editor übersteht einen Seitenwechsel.** An Elemente gebundene Module
  starten bei jeder Navigation neu, die Bearbeitungsseite lädt ihren Editor nach
  einem Zurück also wieder, und Speichern ohne Modul löscht nicht mehr, was du
  geschrieben hattest.
- **Ein Slug ist ein lokaler Schlüssel, kein Name auf der Leitung.** Halbe Namen,
  fehlende Namen und drei Schreibweisen desselben Namens kamen alle daher, dass
  das eine für das andere gehalten wurde.
- **Der Zirkel fiel über ein Medienfeld, das keine Liste war**, und riss dann die
  ganze Seite mit, statt nur diesen einen Beitrag.
- **Menschen auf datenschutzstrengen Servern können dir wieder folgen.** Manche
  Server geben den öffentlichen Schlüssel eines Kontos nur an eine signierte
  Anfrage heraus. Klonkt fragte ohne Signatur, wurde abgewiesen und konnte die
  gerade eingegangene Folge-Anfrage deshalb nicht prüfen — sie wurde abgelehnt,
  und der andere Server versuchte es tagelang erneut. Klonkt signiert diese
  Abfrage jetzt, und solche Follows kommen durch. Das betraf auch alles andere,
  was von so einem Server geholt wurde: Profile, Beiträge und Antworten.
- **Antworten anderer kommen jetzt im Verlauf an.** Antwortete jemand auf einen
  Beitrag in einem Gespräch, an dem du beteiligt warst, leitete dessen Server die
  Antwort an dich weiter — und sie wurde abgewiesen, weil ein weiterleitender
  Server mit seinem eigenen Schlüssel signiert und nicht mit dem des Autors.
  Verläufe waren auf deiner Seite dadurch stillschweigend unvollständig. Eine
  solche Antwort wird jetzt an der Quelle geprüft statt abgewiesen: der Beitrag
  wird bei dem Server geholt, der ihn beherbergt, und nur das von dort wird
  gespeichert. Eine weitergeleitete Löschung wird weiterhin abgewiesen, denn ein
  gelöschter Beitrag lässt sich nicht prüfen.
- **Ein Like oder Boost sieht überall gleich aus.** Derselbe Beitrag konnte in
  der Zeitung als geliked und auf der Interact-Seite als nicht geliked
  erscheinen, weil beide eine eigene Buchführung hatten. Es gibt jetzt nur noch
  eine, also stimmen die Schaltflächen überein — auch für alles, worauf du vor
  dieser Version schon reagiert hast; das wird beim Aktualisieren der Seite
  automatisch übernommen.
- **Ein Like aus einer App bleibt jetzt bestehen.** Ein Like aus Shaer wurde
  zwar gespeichert, aber die App bekam das nie zurück, sodass das Herz beim
  nächsten Laden wieder aussprang — und weil die App das Like nie sah, konnte sie
  es nur erneut senden und nie zurücknehmen. Das Zurücknehmen aus einer App
  funktioniert jetzt.

### Sicherheit
- **Bezahlte Beiträge gaben ihren vollen Inhalt über den Outbox und den
  Follower-Backfill preis.** Die Schwärzung selbst funktionierte; die Abfragen
  reichten ihr eine Zeile ohne die Spalte `paid`, also las das Tor `undefined`,
  ließ alles durch und sagte nichts. Beide Abfragen holen jetzt, worüber sie
  entscheiden, und ein Test bewacht die Art des Fehlers statt dieses einen Falls.
- **Fan-only-Beiträge gingen mit einem öffentlichen Etikett hinaus.** Sie waren
  richtig adressiert, aber falsch beschrieben — und so einen Widerspruch löst ein
  fremder Server genau in die falsche Richtung auf.
- **Ein Leck zwischen Seiten im Tracker-Export.** Eine Seite kam über den
  Exporter an die Zeilen einer anderen.
- **Das Playlist-Tor öffnet jetzt nur noch Dateien der Seite selbst.**
- **Ein Schlüssel ist an den Akteur gebunden, für den er spricht.** Eine Signatur
  wird nur akzeptiert, wenn Schlüssel, Eigentümer und Akteur übereinstimmen;
  vorher konnte ein Schlüssel für jemanden bürgen, zu dem er keine Beziehung
  hatte.
- **OpenWebAuth entpackt PKCS#1 v1.5 selbst**, ohne frühen Ausstieg und mit einer
  Obergrenze für Versuche. Node hat den Padding-Modus, der das erledigte,
  entfernt, weil er über Timing leckt (CVE-2023-46809, der Marvin-Angriff); es
  von Hand zu tun hält den Pfad gleich lang und schließt das Orakel, statt es
  wieder zu öffnen.

- **Aktualisierte Komponenten schließen sieben Sicherheitshinweise.** Der
  schwerwiegendste steckte in der Bibliothek, die von außen eintreffende
  Beiträge säubert: ein sorgfältig gebauter Beitrag konnte ein Skript daran
  vorbeischmuggeln, und ein Skript, das auf deiner Seite läuft, kann in deinem
  Namen handeln. Gleichzeitig ging der Mailversand drei Hauptversionen weiter
  und schloss damit eine Reihe von Lücken — darunter eine, bei der ein
  präparierter Name Befehle in das Gespräch mit dem Mailserver einschleusen
  konnte, und eine, bei der eine Nachricht bei einer anderen Domain landen
  konnte als der adressierten. An Aussehen und Verhalten von Klonkt ändert das
  nichts. Ein Hinweis bleibt bewusst offen: er betrifft eine Art, Bezeichner zu
  erzeugen, die Klonkt nicht verwendet.

## [1.6.0] · 2026-07-31

### Hinzugefügt
- **Guardians (FEP-633c).** Ein Konto kann jetzt von einer oder mehreren
  Guardians behütet werden, so wie ein Kind Eltern hat. Eine Guardian bietet an,
  sich um jemanden zu kümmern; der Ward nimmt in seinen eigenen Nachrichten an,
  und etwaige bestehende Guardians stimmen mit zu, sodass sich niemand allein an
  ein Kind hängen kann. Nach der Zusage erscheint die Guardian am Actor des Wards
  (`shaer:guardians`) und ist erreichbar, wenn der Ward um Hilfe ruft. Es baut auf
  gewöhnlichem ActivityPub auf, Guardian und Ward dürfen also auf verschiedenen
  Servern liegen.
- **Eine Guardian-App zum Installieren.** Eine eigene, installierbare Ecke unter
  `/guardian` für Guardians: Wards hinzufügen und verwalten, ein Nachrichten-
  zentrum für eingehende Hilferufe und eigene Meldungen für Hilferufe und
  Vormundschafts-Verkehr, auch bei geschlossener App.
- **Vormundschaftsangebote landen in deinen Nachrichten.** Wenn dir jemand
  anbietet, deine Guardian zu werden, erscheint das in deinen eigenen Nachrichten
  als klarer Eintrag mit Annehmen und Ablehnen, sodass du dort antwortest, wo du
  ohnehin deine Nachrichten liest, nicht an einer separaten Stelle.
- **Die Inhaberin kann ihre Inbox über C2S lesen.** Ein GET auf die Inbox mit
  dem eigenen Bearer liefert aktuelle eingegangene Beiträge (die Konten, denen
  du folgst) als Create(Note)-Einträge, damit eine verbundene App (Shaer) einen
  vereinten Feed bauen kann. Für alle anderen bleibt die Inbox write-only.
- **"Mehr laden" in den Feeds.** Solo (Start), Zirkel, Zeitung und Nachrichten
  laden jetzt in Blöcken von 72 mit einem "Mehr laden"-Button statt einer harten
  Grenze, sodass ältere Einträge wieder erreichbar sind. 72 ist durch 2, 3 und 4
  teilbar, damit die Rasteransichten immer mit einer vollen Reihe enden. Das
  Nachladen ist sofort (htmx), Suche und Filter in Nachrichten funktionieren über
  alle Seiten, und der Button verschwindet auf der letzten Seite.
- **"Über das Fediverse interagieren" neben Teilen.** Auf einem Beitrag bekommen
  Besucher neben Teilen einen Button, um von ihrem eigenen Fediverse-Server zu
  antworten, zu liken oder zu boosten (fragt nach deinem Server und übergibt an
  deine Instanz). Für die Seiteninhaberin und bei ausgeschalteter Föderation
  ausgeblendet.
- **FEDERATION.md (FEP-67ff).** Die Repo-Wurzel dokumentiert jetzt, was Klonkt
  auf der Leitung spricht: ActivityPub S2S und C2S, WebFinger, HTTP Signatures,
  NodeInfo 2.1, OAuth (PKCE), die gesendeten und empfangenen Activities und
  Objekttypen, die Mastodon-kompatiblen Erweiterungsterme und die FEPs, die es
  unterstützt oder verfolgt. Hilft anderen Implementierungen bei der
  Interoperabilität.
- **Nachrichten: deine Umfrage ist beendet.** Wenn eine deiner eigenen Umfragen
  schließt, zeigt Nachrichten einen "Umfrage beendet"-Eintrag mit dem Ergebnis:
  ein Balken je Option mit Prozentwert, plus die Anzahl der Teilnehmer. Er liegt
  unter dem Chip Aktivität und ist wie der Rest durchsuchbar.
- **Nachrichten: schärfere Filter und ein Suchfeld.** Die Filter-Chips sind
  jetzt Nachrichten (@Mentions und private/DM-Antworten), Gespräche (öffentliche
  Antworten), Aktivität (Likes, Boosts, Follows), Moderation (Meldungen) und
  Gesendet, neben Alle. Ein Suchfeld filtert die Liste nach Absender und
  Nachrichtentext und kombiniert sich mit dem aktiven Chip. Komplett
  client-seitig, sofort.
- **Der Antwort-Editor wurde optisch aufgeräumt.** Seine Symbolleiste nutzt jetzt
  dieselben Icons und 32px-Buttons wie der Beitragseditor, aktive Formatierung
  in der Akzentfarbe gefüllt, eine gerahmte Editor-Box mit Fokus-Ring und
  aufgeräumtere Sprach-, Mention- und Anhang-Chips. Eine Editor-Familie auf der
  ganzen Seite.
- **Der Antwort-Editor zeigt, wen du adressierst (reichhaltige Antworten,
  Phase 3).** Eine "An:"-Leiste über dem Editor zeigt die Gesprächspartner (den
  Autor, dem du antwortest, plus die früheren Autoren des Threads) als
  entfernbare Chips, statt deinen Text mit @Mentions zu füllen. Entferne einen
  Chip und diese Person wird nicht mehr erwähnt, getaggt oder angepingt; selbst
  getippte Mentions bleiben im Text. Das Bearbeiten einer gesendeten Antwort
  behält jede Co-Mention.
- **Das Bearbeiten einer gesendeten Antwort nutzt jetzt ebenfalls den
  Rich-Editor.** Die Bearbeiten-Formulare auf Nachrichten und der
  Interaktionsseite öffnen denselben Editor wie neue Antworten (Formatierung
  bleibt, Sprache anpassbar, Vollbild auf Telefonen). Anhänge der Antwort
  überstehen eine Bearbeitung unangetastet.
- **Medien in Antworten (reichhaltige Antworten, Phase 2).** Ziehe, füge ein
  oder wähle Bilder, Audio und Video direkt im Antwort-Editor (die Büroklammer
  funktioniert auf Telefonen). Dateien laden auf deine eigene Seite hoch,
  erscheinen beim Schreiben als entfernbare Chips, reisen als echte Anhänge der
  föderierten Note mit und erscheinen in deinem Thread. Eine Antwort nur mit
  Medien (ohne Text) geht auch.
- **Reichhaltige Antworten (Phase 1).** Das Antworten auf Fediverse-Kommentare
  (inline im Thread und auf der Interaktionsseite) nutzt jetzt einen geteilten
  Rich-Editor: fett, kursiv, Links, Listen und Zitate, plus eine Sprachwahl für
  deine Antwort (als Language-Map der Note mitgesendet). Auf Telefonen öffnet
  der Editor als Vollbild-Ansicht, das Muster, das auf Mobilgeräten wirklich
  funktioniert. Ohne JavaScript funktioniert das einfache Textfeld weiter.
  Medien in Antworten sind die nächste Phase.
- **Verbundene Apps auf deiner Kontoseite widerrufen.** Ein Abschnitt
  "Verbundene Apps" listet jede App auf, der du per OAuth Zugriff gegeben hast
  (Name, Seite, Scope, zuletzt genutzt), mit einem Widerrufen-Knopf. Bereits
  vergebene Tokens erscheinen ebenfalls, da sie immer (gehasht) gespeichert
  waren; das Token selbst wird nie behalten, daher erfolgt der Widerruf über den
  Token-Hash.
- **Der Kontoinhaber kann seine eigenen Follower und Gefolgten über C2S lesen.**
  Die `followers`- und `following`-Sammlungen bleiben für die Öffentlichkeit
  count-only (Datenschutz), aber eine Anfrage mit einem auf diese Seite
  begrenzten C2S-Bearer liefert jetzt die echten Actor-URIs, damit eine App
  (Shaer) eine Freundesliste bauen kann. Für anonyme Aufrufer ändert sich
  nichts.
- **App-Zugriff über OAuth 2.0 (ActivityPub Client-to-Server, Phase 1).** Klonkt
  spricht jetzt den standardmäßigen AP-C2S-Auth-Handshake, damit native und
  Web-Clients (zuerst die Shaer-Apps) sich verbinden können: dynamische
  Client-Registrierung (RFC 7591), ein PKCE-Authorization-Code-Flow mit einem
  Zustimmungsbildschirm, auf dem du wählst, als welche deiner Seiten die App
  posten darf, und Bearer-Tokens (gehasht gespeichert, einmalige Codes). Das
  Actor-Dokument bewirbt die OAuth- und uploadMedia-Endpunkte und
  `/.well-known/oauth-authorization-server` (RFC 8414) liefert die Metadaten,
  sodass Clients alles entdecken statt Pfade festzuschreiben. Nur öffentliche
  Clients + PKCE, keine Client-Secrets.
- **Die Outbox nimmt Beiträge von Apps an (C2S, Phase 1 komplett).** Ein
  `POST` mit Bearer-Token an `/ap/users/:slug/outbox` steuert jetzt dein Konto
  aus einer App: einen Beitrag veröffentlichen, antworten, liken, teilen, folgen
  und all das rückgängig machen. Aktivitäten laufen über dieselbe
  Zustell-Maschinerie wie die Web-UI; eine nackte Note wird laut Spezifikation in
  ein Create verpackt; Inhalt wird bereinigt; das Token ist an eine Seite
  gebunden. Hinweis: Das ist ActivityPub C2S, das die Shaer-Apps sprechen.
  Mastodon-Clients (Ivory usw.) nutzen Mastodons eigene API und werden hier nicht
  unterstützt.

### Behoben
- **OAuth-Zustimmung übergibt jetzt zuverlässig an native Apps.** Nach
  Allow/Deny war die Weiterleitung an ein natives Custom-Scheme (z. B.
  `com.klonkt.shaer:/oauth`) ein einfacher 302, den mobile Browser stillschweigend
  verwerfen. Der Zustimmungsschritt liefert nun eine kleine Zwischenseite für
  Nicht-http-Redirect-URIs, die automatisch weiterleitet und einen "App öffnen"-
  Tipp-Link bietet (ein Tipp startet die App auf Android zuverlässig; iOS'
  Web-Auth-Session fängt sie ohnehin ab). Web-Clients (http/https) bekommen
  weiterhin einen 302.
- **Besucher können auf die eigenen Kommentare des Seiteninhabers antworten.**
  Der Knopf "über das Fediverse antworten" erschien nur bei Kommentaren anderer;
  bei den eigenen Kommentaren der Seite in einem Thread bekamen Besucher nichts,
  sodass man dem Autor nicht von der eigenen Instanz aus antworten konnte.

## [1.5.0] · 2026-07-18

### Hinzugefügt
- **Nachrichten: deine Antworten und Meldungen auf einer Seite.** Ein
  Nachrichten-Tab ersetzt Antworten und Meldungen. Ein Strom mit Filterchips
  (Alle, Gespräche, Aktivität, Gesendet): deine eigenen gesendeten Antworten
  stehen mit im Gespräch (mit Bearbeiten und Löschen), Likes und Boosts auf
  denselben Beitrag gruppieren sich zu einer Zeile, private Antworten tragen ein
  Schloss, und Neues seit deinem letzten Besuch bekommt einen Punkt. Das
  Interaktions-Bookmarklet zog mit um. Alte /fediverse- und
  /notifications-Links leiten auf /messages um.
- **Connect: wem du folgst und wer dir folgt auf einer Seite.** Ein Connect-Tab
  ersetzt die getrennten Folge-ich- und Follower-Seiten, mit Richtung pro
  Verbindung (folge ich →, Follower ←, gegenseitig ↔) und, für Konten, an die du
  zustellst, wann sie zuletzt erreicht wurden. Konten, die du nicht mehr
  erreichst, wandern in einen eingeklappten Bereich "Nicht erreichbar" zum
  Aufräumen. Alte /following- und /followers-Links leiten auf /connect um.
- **Eingehende Antworten auf deine Beiträge moderieren.** Als Seiteninhaber
  kannst du eine Antwort jetzt aus deinem Thread entfernen (sie bleibt weg:
  erneute Zustellung und Thread-Auffüllung werden durch einen Tombstone
  blockiert) und sie beim Server des Autors melden, direkt aus dem Thread.
  Funktioniert auch für private Antworten, die sich nicht über den
  Fediverse-Interaktionsfluss behandeln lassen.

### Behoben
- **Ein geboosteter Videobeitrag behält sein Video im Zirkel.** Das Boosten
  eines Nur-Video-Beitrags (Loops.video) speicherte ihn ohne Medien, sodass der
  Zirkel eine nackte Textkachel statt eines Video-Thumbnails zeigte; erneutes
  Boosten konnte das Video sogar aus einer bereits gecachten Kopie löschen.
  Boosts tragen jetzt die vollen typisierten Medien, und ein Refresh löscht
  gecachte Medien nicht mehr.
- **Der Titel der Interaktionsseite folgt deiner Sprache.** "Interacteer via de
  fediverse" stand fest auf Niederländisch im Browser-Tab, auch auf einer
  englischsprachigen Seite.
- **Das Apple-Music-Icon sieht wieder wie das Apple-Logo aus.** Das alte Icon
  war eine entstellte Form.
- **Statistik-Spalten springen in der 30- und 90-Tage-Ansicht nicht mehr.**
  Spalten ohne Datumslabel klappten leicht ein; jede Spalte behält jetzt ihre
  Labelzeile.
- **Private Antworten erscheinen nicht mehr auf der öffentlichen Beitragsseite.**
  Eine Nur-Follower- oder Direkt-(DM-)Antwort auf deinen Beitrag wurde für alle
  im öffentlichen Thread gezeigt. Eingehende Antworten speichern jetzt ihre
  Fediverse-Adressierung; der öffentliche Thread zeigt nur öffentliche und
  ungelistete Antworten. Private erreichen dich weiterhin über Meldungen, mit
  dem zugehörigen Beitrag.
- **Nackte Video/Audio-Embeds laufen nicht mehr über die Spalte hinaus.** Ein
  `.webm` / `.mp4` / `.mp3`-Player passt jetzt in die Inhaltsbreite wie die
  iframe-Embeds; die Breitenregel galt zuvor nur für `iframe`.

## [1.4.0] · 2026-07-14

### Hinzugefügt
- **Follower-Liste mit Zustellstatus.** Ein neuer Fediverse-Tab zeigt, wer dir
  folgt und wann jedes Konto zuletzt erreicht wurde, sodass tote Konten auffallen
  und du sie nach einer Prüfung entfernen kannst.
- **Nackte Medienlinks spielen direkt ab.** Ein einfacher `.webm`-, `.mp4`- oder
  `.mp3`-Link wird jetzt ein echter Player statt eines toten Links.
- **Hashtags, Links und Erwähnungen sind auch auf deiner Seite anklickbar.**
  `#Tags`, URLs und `@Erwähnungen` in einem Beitrag werden zu Links auf der Seite
  selbst, nicht nur in der föderierten Kopie. Erwähnungen werden einmal beim
  Speichern aufgelöst, sodass Seiten schnell bleiben.

### Behoben
- **Antworten, gelöschte und bearbeitete Antworten kommen immer an.** Sie gingen
  verloren, wenn ein Server kurz nicht erreichbar war; sie laufen jetzt über die
  Retry-Warteschlange wie Beiträge.
- **Video-Thumbnails für mehr Videos.** Cover von Videos mit ihren Metadaten am
  Ende der Datei (Loops.video, Handy-Exporte) bekommen jetzt ein Thumbnail statt
  keines.
- **Ein reines Video-Cover zeigt ein Posterbild auf der Beitragsseite.** Es bleibt
  in der Solo-Ansicht nicht mehr leer.
- **Die installierte App zeigt bei wackeligem Start keine alten Daten mehr.** Ein
  Kaltstart bei schlechter Verbindung aktualisiert jetzt, statt eine veraltete
  Seite zu zeigen.
- **Die Updates-Seite folgt deinem Branch.** Auf dem Stable-Branch siehst du die
  Änderungen von main nicht mehr als „neueste“.

## [1.3.5] — 2026-07-04

### Behoben
- **Umfragen behalten ihr Cover, wenn sie geboostet werden.** Eine Umfrage mit
  Musik oder Embed wurde ohne Cover föderiert, sodass eine geteilte Umfrage eine
  leere Kachel zeigte; das Cover reist jetzt mit.
- **Die Updates-Seite der Android-App zeigt, was wirklich installierbar ist.**
  Sie las den neuesten Release-Branch, der der Handy-Build kurzzeitig
  vorauslaufen konnte — Aktualisieren installierte dann dieselbe Version erneut.
  Sie liest jetzt die Version des Handy-Bundles selbst.

## [1.3.4] — 2026-07-04

### Behoben
- **Boosts, die ihr Cover verloren hatten, bekommen es automatisch zurück.**
  Beiträge, die du vor dem Cover-Fix geboostet hast, waren ohne Artwork
  gespeichert; sie werden beim nächsten Neustart einmalig aufgefrischt. Ist der
  Heimserver eines Beitrags in dem Moment kurz nicht erreichbar, wird es bei den
  nächsten Neustarts erneut versucht statt endgültig übersprungen. Einen Beitrag
  erneut zu boosten aktualisiert jetzt ebenfalls die gespeicherte Kopie (Cover,
  Inhalt) — aus dem Feed wie von der Interact-Seite.

## [1.3.3] — 2026-07-03

### Behoben
- **Geteilte Musikbeiträge behalten ihr Cover.** Wenn du einen Titel von jemandem
  geteilt (geboostet) hast, dem du nicht folgst, fehlte das Cover; es wird jetzt
  angezeigt, genau wie bei Personen, denen du folgst.

## [1.3.2] — 2026-07-02

### Behoben
- **Die Updates-Seite funktioniert jetzt in der Android-App.** Sie zeigt ab
  sofort die neueste verfügbare Version, und der Aktualisieren-Button lädt und
  installiert sie direkt auf dem Handy (Beiträge und Einstellungen bleiben
  erhalten).

## [1.3.1] — 2026-07-02

### Behoben
- **Musik läuft auf Android im Hintergrund weiter.** Wenn ein Titel endete,
  während das Handy gesperrt oder die App im Hintergrund war, startete der
  nächste Titel und stoppte nach einer Sekunde wieder. Der Player führt die
  Warteschlange jetzt als einen durchgehenden Stream zu, sodass das
  Weiterspringen zum nächsten Titel nicht mehr als "neue" Wiedergabe zählt,
  die der Browser pausieren darf.

## [1.3.0] — 2026-07-02

### Hinzugefügt
- **Wähle eine helle oder dunkle Teilen-Karte.** Das automatisch erzeugte Teilbild folgt deinem
  Site-Thema; unter Verwaltung → SEO kannst du es jetzt fest auf hell oder dunkel stellen.
- **Eine Erwähnung ist jetzt eine Benachrichtigung.** Wenn dich jemand im Fediverse in einem
  Beitrag erwähnt — auch in einem, der keine Antwort an dich ist — erscheint das in deinen
  Fediverse-Benachrichtigungen mit einem Link zum Original.
- **Cover-Art bei offen geteiltem Audio.** Ein offen im Fediverse geteilter Track trägt jetzt sein
  Cover (oder das Beitragscover) mit, sodass Audio-Player, die Artwork unterstützen, es statt einer
  leeren Kachel anzeigen.
- **Einen Beitrag im Fediverse melden.** Von einem Fediverse-Beitrag aus kannst du ihn jetzt den
  Moderatoren seines Heimatservers melden, mit optionaler Begründung — und meldet jemand deine Seite,
  erscheint die Meldung in deinen Fediverse-Benachrichtigungen.
- **Sprache eines Beitrags festlegen.** Wähle, in welcher Sprache du einen Beitrag geschrieben hast —
  im Fediverse funktionieren damit der Sprachfilter der Timeline und die Übersetzen-Schaltfläche.
- **Alt-Text für Bilder.** Gib deinem Titelbild eine Beschreibung (Inline-Bilder behalten ihren
  eigenen Alt-Text) — sie föderiert ins Fediverse und lässt Screenreader das Bild beschreiben.
- **Erwähne Personen in einem Beitrag.** `@benutzer@server` in einem Beitrag verlinkt jetzt auf ihr
  Profil und benachrichtigt sie im Fediverse — auch wenn sie dir nicht folgen — wie eine Erwähnung
  in einer Antwort.
- **Kurze Videos im Feed spielen automatisch ab und wiederholen sich.** Ein animiertes Cover oder ein
  kurzer (≤30s) Clip im News-Feed wird jetzt automatisch stumm in Schleife abgespielt, wie ein GIF;
  längere Videos behalten ihre Steuerung.
- **Über Fediverse-Umfragen abstimmen.** Eine Umfrage von einem Konto, dem du folgst, erscheint jetzt
  im News-Feed mit Optionen und aktuellen Ergebnissen, und du kannst abstimmen — das föderiert zurück
  wie eine normale Mastodon-Stimme.
- **Erstelle eigene Umfragen.** Ein Beitrag kann jetzt eine Umfrage enthalten (Einfach- oder
  Mehrfachauswahl, mit einer Laufzeit). Sie föderiert als echte Fediverse-Umfrage, sodass deine
  Mastodon-Follower aus ihrer eigenen App abstimmen können; die Live-Ergebnisse stehen am Beitrag und
  die Umfrage schließt sich selbst, sobald die Zeit abgelaufen ist.

### Geändert
- **Audio offen zu teilen ist jetzt unumkehrbar.** Sobald ein Track offen im Fediverse geteilt wurde,
  ist die Datei verbreitet — erneutes "Schließen" wäre Scheinsicherheit. Der Editor sperrt die Wahl
  nach dem Öffnen und warnt dich, bevor du sie ankreuzt.

### Behoben
- **Entfernte Videos zeigen ein Vorschaubild.** Ein Video im News-Feed oder auf einer Zirkel-Kachel
  (z.B. von Loops oder PeerTube) erschien als schwarze Fläche, bis man auf Abspielen drückte; jetzt
  gibt es ein echtes Posterbild. (Längere Videos behalten bewusst ihre Steuerung — nur Clips unter
  30 Sekunden laufen automatisch wie ein GIF.)
- **Erwähnungen, Hashtags und Links in Klammern funktionieren jetzt.** Eine Erwähnung wie
  `(@benutzer@server)`, ein `(#hashtag)` oder eine URL in Klammern föderierte als reiner Text —
  und die erwähnte Person wurde nie benachrichtigt. Sie verlinken (und benachrichtigen) jetzt wie
  ohne Klammern.
- **Nackte Webadressen werden im Fediverse zu Links.** Eine einfache URL in einem Beitrag oder einer
  Antwort föderiert jetzt als klickbarer Link statt als reiner Text.

## [1.2.0] — 2026-07-01

### Hinzugefügt
- **PeerTube-Videos im Feed.** Ein PeerTube-Link in einem Beitrag zeigt jetzt einen eingebetteten
  Player im News-Feed, wie es YouTube, Spotify und SoundCloud bereits taten.
- **Helle Teilen-Bilder.** Seiten mit einem hellen Standard-Theme erhalten beim Teilen einer Seite
  nun eine passende helle Open-Graph-Karte statt immer einer dunklen.
- **Eigene Besuche aus der Statistik ausschließen.** Als Administrator kannst du jetzt deine eigene
  IP-Adresse aus deiner Seitenstatistik ausschließen, für ein wahreres Bild der echten Besucher.
- **Rechtsklick „Speichern" ist bei Covern, Bildern und Videos deaktiviert** — eine leichte Hürde,
  damit das Artwork nicht mit einem Klick gespeichert werden kann (Reibung, kein Schutz).

### Behoben
- **Animierte Video-Cover werden jetzt überall korrekt angezeigt.** Im Zirkel und im Raster konnten
  sie als kaputtes Bild oder leere Kachel erscheinen; sie werden nun als echtes, sich wiederholendes
  Video angezeigt, das das Quadrat füllt, zentriert. Ein Rechtsklick auf ein Cover zeigt das normale
  Link-Menü statt der Video-Steuerung des Browsers.
- **Jemandem zu folgen bleibt nicht mehr hängen.** Eine Follow-Anfrage, deren erste Zustellung
  fehlschlägt (der andere Server kurz nicht erreichbar), wird jetzt automatisch mit Backoff erneut
  versucht, statt für immer auf „ausstehend" zu bleiben.
- **Geboostete Beiträge zeigen ihren echten Text** im Zirkel, statt eines „RE: <Link>"-Präfixes.
- **Robustere Fediverse-Verarbeitung** — strengere Signaturprüfungen bei eingehenden Aktivitäten,
  Blockierungen erfassen jetzt auch einen Boost eines blockierten Autors, und die Synchronisierung
  angehefteter Beiträge kollidiert nicht mehr, wenn du mehrmals schnell speicherst.

## [1.1.0] — 2026-06-30

### Hinzugefügt
- **Animierte Cover spielen überall flüssig.** Lade ein animiertes WebP als Cover hoch, und Klonkt
  erstellt zusätzlich ein stummes, sich wiederholendes Video davon. iOS Safari — wo animiertes WebP
  ruckelt — bekommt das flüssige Video, jeder andere Browser behält das scharfe WebP, und im Fediverse
  federiert das Cover als Video, das in Mastodon und seinen Apps abspielt. Sichtbar im Beitrag, im
  Raster, im Feed und bei verwandten Beiträgen.
- **Medienbibliothek (Verwaltung → Medien).** Sieh jedes hochgeladene Bild, wo es verwendet wird,
  kopiere die URL und räume ungenutzte Dateien mit einem Klick auf — einschließlich des übrigen
  Videos/Posters eines animierten Covers. Bilder, Audio und Playlists teilen sich jetzt eine Tab-Leiste.
- **Teilen-Button** unter jedem Beitrag (natives Teilen-Menü oder Link kopieren).
- **Ersetze die Audiodatei eines Tracks**, ohne den Track neu zu erstellen.
- **Musik im Fediverse (erster Schritt).** Audio-Beiträge tragen jetzt schema.org *MusicRecording* /
  *MusicAlbum*-Daten, und ein Schalter pro Beitrag kann einen gehosteten Track als echten
  Fediverse-Audioanhang teilen, der in den Feeds der Follower abspielt.

### Geändert
- **Sauberere Embeds auf Mastodon.** Ein Beitrag mit einem YouTube/Spotify/SoundCloud-Link lässt
  Mastodon jetzt seine Player-Karte anzeigen; Link-only-Tracks teilen ihre Streaming-Links. Das Cover
  bleibt in anderen Klonkt-Feeds sichtbar. (Auf deiner eigenen Seite ändert sich nichts — Player und
  Cover werden wie zuvor angezeigt.)
- **Zirkel bleiben auf die Fediverse-Art synchron** — Bearbeitungen und verpasste Beiträge holen über
  Standard-ActivityPub automatisch auf, sodass ein Zirkel nicht mehr veraltet.
- **Alles, was Klonkt federiert, ist jetzt gültiges AS2 / JSON-LD**, durch einen Test abgesichert,
  damit striktere Server es akzeptieren.
- Die Trackliste ist **nach Neueste zuerst** sortiert.

### Behoben
- **Animierte WebP-Cover werden nicht mehr auf ein einzelnes Bild eingefroren** (der Zuschneide-Editor
  und der Thumbnailer machten sie statisch).
- **Link-only-Tracks** (Spotify/YouTube, keine hochgeladene Datei) lassen sich wieder in einen Beitrag
  einfügen.
- **Link-Vorschauen** (og:image / Twitter-Karte) verwenden jetzt absolute Bild-URLs, damit sie auf
  Signal, WhatsApp und anderen Scrapern erscheinen.
- Mehrere **Fediverse-Zustellungs-Fixes**: Cover/Links werden auf Mastodon keine schwarze Kachel mehr,
  rohe Audiodateien überladen keinen Beitrag, der bereits einen Player hat, und tote Links eines
  umbenannten Remote-Beitrags heilen sich selbst.
- Der **mobile Feed** lädt Cover in voller Auflösung; lange Titel brechen um, statt überzulaufen.
- **Self-Hosting-Updates** sind zuverlässiger: ein erneuter Lauf des Installers behält deinen Kanal,
  und der Updater startet nicht mehr neu (oder behauptet kein Update), wenn du bereits aktuell bist.

## [1.0.0] — 2026-06-30

### Hinzugefügt
- **Klonkt ist jetzt im Fediverse (ActivityPub).** Deine Seite ist ein echtes
  Fediverse-Konto: Menschen auf **Mastodon** — oder auf einem anderen **Klonkt** — können
  dir folgen, und deine Beiträge landen in ihren Feeds. Du kannst Konten folgen und ihre
  Beiträge in einem **News**-Feed lesen, **Benachrichtigungen** erhalten und Beiträge
  **liken, teilen und beantworten**. Eingehende Aktivität wird überprüft, sodass gefälschte
  Antworten, Likes und Follower abgewiesen werden.
- **Jede:r kann deine Beiträge aus dem Fediverse beantworten, liken oder teilen** —
  Besucher:innen interagieren von ihrem eigenen Konto aus (sie geben einfach ihren Server
  ein); ein Konto auf deiner Seite ist nicht nötig.
- **Circles**: Folge anderen **Klonkt**-Seiten und zeigt euch gegenseitig die öffentlichen
  Beiträge in eurem **Circle** — dezentral, ohne zentrale Plattform.
- **Sensible (NSFW) Beiträge** mit eigenem Warnhinweis-Text: auf der ganzen Seite
  verschwommen mit Klick zum Anzeigen, und im Fediverse als Inhaltswarnung dargestellt.
- **Blockiere** ein Konto oder eine ganze Domain, von der du lieber nichts hören möchtest.
- Die Suche findet jetzt auch **Tracks** (nach Titel, Künstler:in und Album), direkt aus den
  Ergebnissen abspielbar mit einem Link zum Beitrag, in dem sie vorkommen — und die
  Beitragssuche zeigt Treffer schon beim Tippen.
- **Live-Theme-Vorschau** in Verwaltung → Seiteneinstellungen: Akzent, Theme und Palette
  aktualisieren sich sofort, noch bevor du speicherst.
- Hochgeladene Bilder werden automatisch zu **WebP** optimiert, für schnellere Seiten.
- Ein großzügigeres **mobiles Schreiberlebnis**: Tippe, um einen ablenkungsfreien
  Vollbild-Editor zu öffnen, wobei die Formatierungsleiste über der Tastatur sichtbar bleibt.

### Geändert
- **Paletten auf 8 überarbeitet**: das neutrale **Klonkt** (goldener Akzent) ist der neue
  Standard, dazu sieben Vollfarb-Themes — **Forest**, **Ocean**, **Teal**, **Lilac**,
  **Sunset**, **Candy** und **Amber**.

### Entfernt
- **Hub-Modus** — **Klonkt** ist jetzt **solo oder Circles**; ein Kollektiv oder Label baust
  du über **Circles** auf (föderierte, eigenständige Seiten).
- **Native Kommentare und Google-Login** — Antworten, Likes und Boosts laufen jetzt komplett
  über das Fediverse.
- **Lokale Favoriten (♥)** — ersetzt durch das ⭐ Fediverse-Like.

### Behoben
- Der Mini-Player springt und scrollt zum gerade laufenden Track — auch aus einem Album oder
  einer Playlist — und hält ihn hervorgehoben.
- Leere Album-/Playlist-Cover greifen jetzt auf das Cover des ersten Tracks zurück.
- Ein Profilfoto, das nach dem Wechsel zu **WebP** im Header kaputtging, repariert sich nun
  selbst.
- Viele Korrekturen am **mobilen Beitrags-Editor**: zuverlässiges Scrollen, eine
  Formatierungsleiste, die an Ort und Stelle bleibt, keine Seitensprünge beim Tippen auf eine
  Schaltfläche, und eine Speicherleiste, die direkt über der Tastatur sitzt.

## [1.0.0-beta.2] — 2026-06-19

Erste Veröffentlichung, bei der wir die Version aktiv mitverfolgen (im Fußbereich angezeigt —
klick darauf für diese Seite).

### Hinzugefügt
- Versionsverfolgung: Die Versionsnummer im Fußbereich verlinkt auf diese Changelog-Seite.
- Acht Premium-Funktionen (über **Patreon** freigeschaltet): Newsletter/Mailingliste,
  Download-für-E-Mail, Veröffentlichungsplanung + Vorschauen nur für Fans, **EPK**/Pressekit,
  Profi-Statistiken, Link-in-Bio + Klickstatistiken, einbettbarer Player sowie Konzertkalender
  + Benachrichtigung.
- Newsletter-Anmeldefeld im Fußbereich (ein/aus in Verwaltung → Einstellungen).
- **SMTP**-Einstellungen in Verwaltung → Einstellungen konfigurierbar (keine Bearbeitung der
  Konfigurationsdatei mehr nötig), mit einer Test-Mail-Schaltfläche.

### Geändert
- Aufgeräumtere Einstellungsformulare (gestapelte Beschriftungen, Eingabefelder in voller
  Breite).
- Das **EPK**/Pressekit zeigt die 10 meistgehörten Tracks.
- Schönere 404-Seite (mobilfreundlich) und klarere Login-Fehlermeldungen.

### Behoben
- Der seitenweite Audioplayer lud keine Tracks.
- Schaltflächentext wurde beim Überfahren unlesbar.
- Datumsauswahlen folgen jetzt dem Theme.
- Die Vor-/Zurück-Navigation zeigt keinen doppelten Header mehr.
