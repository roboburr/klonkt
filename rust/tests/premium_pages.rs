//! De premium- en audiopagina's: de perskit, de nieuwsbrief, de downloads voor
//! een e-mailadres, de link-in-bio, de speler voor in een iframe en de
//! agenda. De vergelijking byte voor byte met Node doet tools/parity.mjs; hier
//! staat wat de pagina's in elk geval moeten doen: hun poorten (premium,
//! audio, de agenda), de links met een token, de formulieren en het bestand.

mod common;

use std::path::PathBuf;

use common::{FORM, HASH, TestApp, cookie};
use rusqlite::params;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const HOST: (&str, &str) = ("host", "klonkt.test");

/// Een map voor de audiobestanden van één toets.
struct AudioDir(PathBuf);

impl AudioDir {
    fn new(name: &str) -> AudioDir {
        let dir = std::env::temp_dir().join(format!("klonkt-premium-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        AudioDir(dir)
    }
}

impl Drop for AudioDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Een site `band` met nummers (één te downloaden, met een bestand), een
/// bericht met een spelercode, profiellinks en een optreden.
fn klonkt(env: &[(&str, &str)], premium: bool) -> TestApp {
    let t = TestApp::new(env);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@klonkt.test', ?, 'god')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.exec(
        "UPDATE sites SET title = 'Band', tagline = 'Een band', profile_links = ? WHERE id = 's1'",
        params![r#"[{"platform":"bandcamp","url":"https://band.example/"},null,{"platform":"x","url":"javascript:alert(1)"},{"platform":"mail","url":"mailto:a@b.nl"}]"#],
    );
    if premium {
        t.exec("INSERT INTO app_settings (key, value) VALUES ('patreon_entitled', '1')", []);
    }
    t.exec("INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES ('m1', 's1', 'een.flac', 'audio/flac', 4, '/x/een.flac')", []);
    t.exec("INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES ('m2', 's1', 'twee.mp3', 'audio/mpeg', 4, '/x/twee.mp3')", []);
    t.exec(
        "INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, position, downloadable) VALUES ('t1', 's1', 'Één </script><b>', 'Band', 200, 'm1', 1, 1)",
        [],
    );
    t.exec("INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, position) VALUES ('t2', 's1', 'Twee', 'Band', 61, 'm2', 2)", []);
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status) VALUES ('p1', 's1', 'u1', 'single', 'Single', '[[track:t2]]', 'published')",
        [],
    );
    t.exec("INSERT INTO shows (id, site_id, date, time, city, venue) VALUES ('sh1', 's1', '2999-05-04', '20:00', 'Utrecht', 'Tivoli')", []);
    t.exec("INSERT INTO shows (id, site_id, date, city) VALUES ('sh0', 's1', '2000-01-01', 'Vroeger')", []);
    t
}

fn setting(t: &TestApp, key: &str, value: &str) {
    t.exec("INSERT OR REPLACE INTO app_settings (key, value) VALUES (?, ?)", params![key, value]);
}

async fn get(t: &TestApp, uri: &str) -> common::TestResponse {
    t.get_with(uri, &[HOST]).await
}

async fn post(t: &TestApp, uri: &str, body: &str, extra: &[(&str, &str)]) -> common::TestResponse {
    let mut headers = vec![FORM, HOST];
    headers.extend_from_slice(extra);
    t.send("POST", uri, &headers, body).await
}

/// Een nep-SMTP-server voor één mail; geeft wat hij hoorde.
async fn smtp_server() -> (u16, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, mut write) = socket.into_split();
        let mut lines = BufReader::new(read).lines();
        let mut heard = Vec::new();
        write.write_all(b"220 nep.test ESMTP\r\n").await.unwrap();
        let mut data = false;
        while let Ok(Some(line)) = lines.next_line().await {
            heard.push(line.clone());
            let reply: &[u8] = if data {
                if line == "." {
                    data = false;
                    b"250 2.0.0 aangenomen\r\n"
                } else {
                    continue;
                }
            } else if line.starts_with("EHLO") {
                b"250-nep.test\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n"
            } else if line.starts_with("AUTH") {
                b"235 2.7.0 goed\r\n"
            } else if line == "DATA" {
                data = true;
                b"354 ga je gang\r\n"
            } else if line == "QUIT" {
                write.write_all(b"221 dag\r\n").await.unwrap();
                break;
            } else {
                b"250 2.0.0 goed\r\n"
            };
            write.write_all(reply).await.unwrap();
        }
        heard
    });
    (port, task)
}

fn smtp(t: &TestApp, port: u16) {
    for (k, v) in [
        ("smtp_host", "127.0.0.1".to_owned()),
        ("smtp_port", port.to_string()),
        ("smtp_user", "klonkt".to_owned()),
        ("smtp_pass", "geheim".to_owned()),
        ("smtp_from", "Klonkt <noreply@klonkt.test>".to_owned()),
    ] {
        setting(t, k, &v);
    }
}

#[tokio::test]
async fn zonder_premium_bestaan_de_paginas_niet() {
    let t = klonkt(&[], false);
    setting(&t, "agenda_enabled", "1");
    for uri in ["/pers", "/nieuwsbrief", "/nieuwsbrief/bevestigen/abc", "/downloads", "/download/t1", "/download/t1/bestand", "/links", "/links/go/0", "/embed", "/shows"] {
        assert_eq!(get(&t, uri).await.status, 404, "{uri}");
    }
    assert_eq!(post(&t, "/nieuwsbrief", "email=a%40b.nl", &[]).await.status, 404);
    assert_eq!(post(&t, "/shows/notify", "email=a%40b.nl", &[]).await.status, 404);
    // Afmelden kan altijd, ook als de premiumlaag uit staat.
    t.exec("INSERT INTO subscribers (id, site_id, email, status, token) VALUES ('x', 's1', 'a@b.nl', 'confirmed', 'tok1')", []);
    let r = get(&t, "/nieuwsbrief/uitschrijven/tok1").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(t.one::<String>("SELECT status FROM subscribers WHERE id = 'x'", []), "unsub");
    // Zonder de premiumlaag (KLONKT_PREMIUM_ENABLED=off) staat alles open.
    let open = t.restart(&[("KLONKT_PREMIUM_ENABLED", "off")]);
    assert_eq!(get(&open, "/pers").await.status, 200);
}

#[tokio::test]
async fn de_perskit_de_links_en_de_agenda() {
    let t = klonkt(&[], true);
    setting(&t, "epk_contact", " boek@band.nl ");
    let r = get(&t, "/PERS/").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("on-epk") && r.body.contains("mailto:boek@band.nl") && r.body.contains("3:20"), "{}", r.body);

    let r = get(&t, "/links").await;
    assert_eq!(r.status, 200);
    // De null valt weg en de nummers tellen in wat overblijft (parseProfileLinks).
    assert!(r.body.contains("/links/go/0\"") && r.body.contains("/links/go/2\"") && !r.body.contains("/links/go/3\""));

    let r = get(&t, "/links/go/0").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("https://band.example/")));
    get(&t, "/links/go/0").await;
    assert_eq!(t.one::<i64>("SELECT clicks FROM link_clicks WHERE url = 'https://band.example/'", []), 2);
    assert_eq!(get(&t, "/links/go/2").await.header("location"), Some("mailto:a@b.nl"));
    assert_eq!(get(&t, "/links/go/1").await.status, 400, "geen javascript:");
    assert_eq!(get(&t, "/links/go/3").await.status, 404, "voorbij het eind");
    assert_eq!(get(&t, "/links/go/9").await.status, 404);
    assert_eq!(get(&t, "/links/go/%E0").await.status, 400, "een parameter die niet te decoderen is");

    // De agenda bestaat pas als Beheer hem aanzette.
    assert_eq!(get(&t, "/shows").await.status, 404);
    setting(&t, "agenda_enabled", "1");
    let r = get(&t, "/shows?ok=1").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Utrecht") && !r.body.contains("Vroeger"), "alleen wat nog komt");
    assert!(r.body.contains(">04<") && r.body.contains("05/2999"));
}

#[tokio::test]
async fn inschrijven_zonder_smtp_is_meteen_bevestigd() {
    let t = klonkt(&[], true);
    let r = post(&t, "/nieuwsbrief", "email=%20Fan%40Band.NL%20", &[]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(t.one::<String>("SELECT status || ' ' || source FROM subscribers WHERE email = 'fan@band.nl'", []), "confirmed widget");

    let r = post(&t, "/nieuwsbrief", "email=geen-adres", &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("nl-btn-ghost\" href=\"/nieuwsbrief\""), "terug naar het formulier");
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM subscribers WHERE email = 'geen-adres'", []), 0);
    // Een `email` die geen tekst is, is leeg (formText): het gewone foutbericht.
    let r = post(&t, "/nieuwsbrief", "email=a&email=b", &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("nl-btn-ghost\" href=\"/nieuwsbrief\""), "terug naar het formulier");

    // De agenda: zonder SMTP meteen bevestigd en terug naar de agenda.
    setting(&t, "agenda_enabled", "1");
    let r = post(&t, "/shows/notify", "email=show%40fan.nl", &[]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/shows?ok=1")));
    assert_eq!(t.one::<String>("SELECT source FROM subscribers WHERE email = 'show@fan.nl'", []), "notify");
    let r = post(&t, "/shows/notify", "email=x", &[]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Controleer je e-mailadres."));
}

#[tokio::test]
async fn met_smtp_volgt_de_bevestiging_per_mail() {
    let t = klonkt(&[("PUBLIC_BASE_URL", "https://band.example/")], true);
    let (port, server) = smtp_server().await;
    smtp(&t, port);
    let r = post(&t, "/nieuwsbrief", "email=Fan%40Band.NL", &[]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("<strong>Fan@Band.NL</strong>"), "kijk in je mail, met het adres zoals het ingevuld werd");
    let heard = server.await.unwrap();
    // Het domein in kleine letters, zoals nodemailer het schreef.
    assert!(heard.iter().any(|l| l == "RCPT TO:<Fan@band.nl>"), "{heard:?}");
    let token: String = t.one("SELECT token FROM subscribers WHERE email = 'fan@band.nl' AND status = 'pending'", []);
    assert_eq!(token.len(), 48);

    let r = get(&t, &format!("/nieuwsbrief/bevestigen/{token}")).await;
    assert_eq!(r.status, 200);
    assert_eq!(t.one::<String>("SELECT status FROM subscribers WHERE token = ?", [&token]), "confirmed");
    // Een onbekende token is een nette melding, geen fout.
    assert_eq!(get(&t, "/nieuwsbrief/bevestigen/onbekend").await.status, 200);

    // Een server die niet antwoordt: de melding, en de inschrijving wacht.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    smtp(&t, closed);
    let r = post(&t, "/nieuwsbrief", "email=twee%40band.nl", &[]).await;
    assert_eq!(r.status, 200);
    assert_eq!(t.one::<String>("SELECT status FROM subscribers WHERE email = 'twee@band.nl'", []), "pending");
    setting(&t, "agenda_enabled", "1");
    let r = post(&t, "/shows/notify", "email=drie%40band.nl", &[]).await;
    assert_eq!(r.header("location"), Some("/shows"), "zonder mail terug naar de agenda zelf");
}

#[tokio::test]
async fn een_nummer_voor_een_adres() {
    let audio = AudioDir::new("download");
    std::fs::write(audio.0.join("een.flac"), b"fLaC").unwrap();
    let t = klonkt(&[("AUDIO_PATH", audio.0.to_str().unwrap())], true);
    let r = get(&t, "/downloads").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("/download/t1") && !r.body.contains("/download/t2"), "alleen wat te downloaden is");
    assert_eq!(get(&t, "/download/t2").await.status, 404, "niet te downloaden");

    // Zonder adres geen bestand.
    let r = get(&t, "/download/t1/bestand").await;
    assert_eq!(r.status, 403);
    let r = post(&t, "/download/t1", "email=nee", &[]).await;
    assert!(r.body.contains("Controleer je e-mailadres."));

    let r = post(&t, "/download/t1", "email=fan%40band.nl", &[]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("/download/t1/bestand"));
    assert_eq!(t.one::<String>("SELECT source || ' ' || status FROM subscribers WHERE email = 'fan@band.nl'", []), "download confirmed");
    let c = cookie(&r);
    let session = t.session(&c).unwrap();
    assert!(session["dl"]["t1"].is_number(), "{session}");

    let r = t.get_with("/download/t1/bestand", &[HOST, ("cookie", &c)]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "fLaC");
    assert_eq!(r.header("content-type"), Some("audio/flac"));
    assert_eq!(r.header("content-length"), Some("4"));
    assert_eq!(r.header("content-disposition"), Some("attachment; filename=\"n scriptb.flac\""));
    assert_eq!(r.header("etag"), None);

    // Weg van de schijf: niet gevonden.
    std::fs::remove_file(audio.0.join("een.flac")).unwrap();
    assert_eq!(t.get_with("/download/t1/bestand", &[HOST, ("cookie", &c)]).await.status, 404);
}

#[tokio::test]
async fn de_speler_mag_overal_in_een_iframe() {
    let t = klonkt(&[], true);
    let r = get(&t, "/embed").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("x-frame-options"), None);
    assert!(r.header("content-security-policy").unwrap().ends_with("frame-ancestors *"));
    assert!(!r.body.contains("<body class"), "zonder de shell");
    // Een titel met </script> breekt niet uit het script.
    assert!(r.body.contains("\\u003c/script>\\u003cb>") && !r.body.contains("</script><b>"), "{}", r.body);

    // Alleen de nummers van het bericht.
    let r = get(&t, "/embed?post=single").await;
    assert!(r.body.contains("\"id\":\"t2\"") && !r.body.contains("\"id\":\"t1\""));
    // Een gewone pagina houdt zijn frameguard.
    assert_eq!(get(&t, "/pers").await.header("x-frame-options"), Some("SAMEORIGIN"));
}

#[tokio::test]
async fn zonder_audio_geen_downloads_en_geen_speler() {
    let t = klonkt(&[("KLONKT_AUDIO", "off")], true);
    for uri in ["/embed", "/downloads", "/download/t1", "/download/t1/bestand"] {
        assert_eq!(get(&t, uri).await.status, 404, "{uri}");
    }
    assert_eq!(post(&t, "/download/t1", "email=a%40b.nl", &[]).await.status, 404);
    assert_eq!(get(&t, "/pers").await.status, 200, "de perskit hangt niet aan audio");
}

#[tokio::test]
async fn de_router_van_express() {
    let t = klonkt(&[], true);
    let options = |uri: &'static str| {
        let t = &t;
        async move { t.send("OPTIONS", uri, &[HOST], "").await }
    };
    let r = options("/nieuwsbrief").await;
    assert_eq!((r.status.as_u16(), r.header("allow"), r.body.as_str()), (200, Some("GET,HEAD,POST"), "GET,HEAD,POST"));
    assert_eq!(options("/shows/notify").await.header("allow"), Some("POST"));
    // Een methode die het pad niet kent: verder naar de 404.
    assert_eq!(t.send("PUT", "/pers", &[HOST], "").await.status, 404);
    assert_eq!(get(&t, "/shows/notify").await.status, 404);
    // Een parameter die niet te decoderen is: een 400, ook zonder premium.
    let closed = klonkt(&[], false);
    assert_eq!(get(&closed, "/nieuwsbrief/uitschrijven/%ZZ").await.status, 400);
    // Een body die bodyParser niet leest, is ook hier een 400.
    let r = t.send("POST", "/nieuwsbrief", &[("content-type", "application/json"), HOST], "{kapot").await;
    assert_eq!(r.status, 400);
}
