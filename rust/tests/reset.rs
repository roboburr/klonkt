//! Het wachtwoord vergeten: de resetlink aanvragen (en per mail krijgen) en
//! gebruiken, uit routes/auth.js en config/mailer.js.

mod common;

use common::{FORM, HASH, TestApp};
use klonkt::routes::reset::hash_token;
use rusqlite::params;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn klonkt(env: &[(&str, &str)]) -> TestApp {
    let t = TestApp::new(env);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@klonkt.test', ?, 'god')",
        params![HASH],
    );
    t
}

async fn request(t: &TestApp, body: &str) -> common::TestResponse {
    t.send("POST", "/auth/reset-request", &[FORM, ("host", "klonkt.test")], body).await
}

async fn apply(t: &TestApp, token: &str, body: &str) -> common::TestResponse {
    t.send("POST", &format!("/auth/reset/{token}"), &[FORM], body).await
}

/// De token uit een resetlink in een tekst.
fn token_in(text: &str) -> Option<String> {
    let at = text.find("/auth/reset/")? + "/auth/reset/".len();
    let token: String = text[at..].chars().take_while(char::is_ascii_hexdigit).collect();
    (token.len() == 64).then_some(token)
}

#[tokio::test]
async fn een_resetlink_aanvragen_en_gebruiken() {
    let t = klonkt(&[]);
    let r = request(&t, "email=%20GOD%40Klonkt.Test%20").await;
    assert_eq!(r.status, 200);
    let token = token_in(&r.body).unwrap_or_else(|| panic!("in ontwikkeling staat de link op de pagina: {}", r.body));
    assert!(r.body.contains(&format!("http://klonkt.test/auth/reset/{token}")), "{}", r.body);
    assert_eq!(t.one::<String>("SELECT reset_token FROM users", []), hash_token(&token), "alleen de hash in de database");
    let expires: String = t.one("SELECT reset_token_expires FROM users", []);
    let minutes = (expires.parse::<jiff::Timestamp>().unwrap().as_millisecond() - jiff::Timestamp::now().as_millisecond()) / 60_000;
    assert!((29..=30).contains(&minutes), "dertig minuten geldig: {expires}");
    let r = t.get(&format!("/auth/reset/{token}")).await;
    assert_eq!((r.status.as_u16(), r.form(&format!("/auth/reset/{token}")), r.alert()), (200, true, None), "het formulier");

    // Een onbekend adres krijgt hetzelfde antwoord, zonder link.
    let r = request(&t, "email=niemand%40klonkt.test").await;
    assert_eq!((r.status.as_u16(), token_in(&r.body)), (200, None));
    assert_eq!(request(&t, "").await.status, 200);

    for (path, body, melding) in [
        ("nep", "new_password=nieuwgeheim&confirm=nieuwgeheim", "Deze reset-link is ongeldig of verlopen."),
        (token.as_str(), "new_password=kort&confirm=kort", "Wachtwoord moet minstens 8 tekens zijn"),
        (token.as_str(), "confirm=nieuwgeheim", "Wachtwoord moet minstens 8 tekens zijn"),
        (token.as_str(), "new_password=nieuwgeheim&confirm=anders123", "Wachtwoorden komen niet overeen"),
        (token.as_str(), "new_password=nieuwgeheim&new_password=nieuwgeheim&confirm=nieuwgeheim", "Wachtwoord moet minstens 8 tekens zijn"),
    ] {
        let r = apply(&t, path, body).await;
        assert_eq!((r.status.as_u16(), r.alert().as_deref()), (200, Some(melding)), "{body}");
    }
    let r = apply(&t, &token, "new_password=nieuwgeheim&confirm=nieuwgeheim").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/auth/admin?success=Wachtwoord%20gereset%20%E2%80%94%20log%20nu%20in."));
    assert_eq!(t.one::<Option<String>>("SELECT reset_token FROM users", []), None);
    assert_eq!(t.send("POST", "/auth/login", &[FORM], "username=god&password=nieuwgeheim").await.status, 302);
    assert_eq!(t.send("POST", "/auth/login", &[FORM], "username=god&password=geheim").await.status, 401);
    // De link is op.
    let r = apply(&t, &token, "new_password=nogeens123&confirm=nogeens123").await;
    assert_eq!(r.alert().as_deref(), Some("Deze reset-link is ongeldig of verlopen."));

    // De vijf aanvragen per uur waren er al; dit is de zesde.
    for _ in 0..2 {
        request(&t, "email=x%40y").await;
    }
    assert_eq!(request(&t, "email=x%40y").await.status, 429);

    assert_eq!(t.get("/auth/reset/%E0").await.status, 400, "de router kon de token niet decoderen");
    let r = t.get(&format!("/auth/reset/{token}")).await;
    assert_eq!((r.status.as_u16(), r.alert()), (200, Some("Deze reset-link is ongeldig of verlopen.".into())), "de link is op");
}

#[tokio::test]
async fn een_verlopen_link_geldt_niet_en_wat_node_liet_gooien_gooit() {
    let t = klonkt(&[]);
    t.exec(
        "UPDATE users SET reset_token = ?, reset_token_expires = '2026-01-01T00:00:00.000Z'",
        params![hash_token("verlopen")],
    );
    let r = apply(&t, "verlopen", "new_password=nieuwgeheim&confirm=nieuwgeheim").await;
    assert_eq!(r.alert().as_deref(), Some("Deze reset-link is ongeldig of verlopen."));

    t.exec("UPDATE users SET reset_token = ?, reset_token_expires = '2999-01-01T00:00:00.000Z'", params![hash_token("geldig")]);
    // Twee gelijke getallen komen langs elke controle, en bcrypt gooit.
    let r = t
        .send("POST", "/auth/reset/geldig", &[("content-type", "application/json")], r#"{"new_password":12345678,"confirm":12345678}"#)
        .await;
    assert_eq!(r.status, 500);
    assert!(r.body.contains("Illegal arguments: number, string"), "{}", r.body);
    assert_eq!(t.one::<String>("SELECT password_hash FROM users", []), HASH);

    // Een `email` die geen tekst is, is leeg (`formText`): het gewone antwoord.
    let r = t.send("POST", "/auth/reset-request", &[("content-type", "application/json")], r#"{"email":5}"#).await;
    assert_eq!(r.status, 200);
}

#[tokio::test]
async fn in_productie_zonder_smtp_staat_de_link_nergens() {
    let t = klonkt(&[("NODE_ENV", "production"), ("PUBLIC_BASE_URL", "https://test.example/")]);
    let r = t
        .send("POST", "/auth/reset-request", &[FORM, ("x-forwarded-proto", "https")], "email=god%40klonkt.test")
        .await;
    assert_eq!((r.status.as_u16(), token_in(&r.body)), (200, None));
    assert_eq!(t.one::<i64>("SELECT length(reset_token) FROM users", []), 64, "de token staat er wel (voor reset-admin)");
}

/// Een SMTP-server die precies één mail aanneemt en alles teruggeeft wat de
/// client zei.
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

#[tokio::test]
async fn met_smtp_gaat_de_link_per_mail() {
    let t = klonkt(&[("SMTP_HOST", "smtp.elders.test"), ("SMTP_USER", "uit-env")]);
    let (port, server) = smtp_server().await;
    // Wat in Beheer staat, gaat voor de omgeving.
    for (k, v) in [
        ("smtp_host", "127.0.0.1".to_owned()),
        ("smtp_port", format!(" {port}abc")),
        ("smtp_user", "klonkt".to_owned()),
        ("smtp_pass", "geheim".to_owned()),
        ("smtp_from", "Klonkt <noreply@klonkt.test>".to_owned()),
    ] {
        t.exec("INSERT INTO app_settings (key, value) VALUES (?, ?)", params![k, v]);
    }
    let r = request(&t, "email=god%40klonkt.test").await;
    assert_eq!((r.status.as_u16(), token_in(&r.body)), (200, None), "met SMTP staat de link niet op de pagina");
    let heard = server.await.unwrap();
    let said = |prefix: &str| heard.iter().find(|l| l.starts_with(prefix)).cloned().unwrap_or_default();
    // base64("\0klonkt\0geheim")
    assert_eq!(said("AUTH"), "AUTH PLAIN AGtsb25rdABnZWhlaW0=");
    assert!(said("MAIL FROM:").starts_with("MAIL FROM:<noreply@klonkt.test>"), "{heard:?}");
    assert_eq!(said("RCPT TO:"), "RCPT TO:<god@klonkt.test>");
    assert_eq!(said("Subject:"), "Subject: Wachtwoord resetten");
    // Quoted-printable breekt lange regels af met een `=` aan het eind.
    let mut body = String::new();
    for line in &heard {
        match line.strip_suffix('=') {
            Some(part) => body.push_str(part),
            None => {
                body.push_str(line);
                body.push('\n');
            }
        }
    }
    let body = body.replace("=3D", "=");
    let token = token_in(&body).unwrap_or_else(|| panic!("de link staat in de mail: {body}"));
    assert!(body.contains(&format!("http://klonkt.test/auth/reset/{token}")), "{body}");
    assert!(body.contains("Reset je wachtwoord via deze link (30 min geldig):"), "{body}");
    assert!(body.contains("text/html"), "ook als HTML: {body}");
    assert_eq!(t.one::<String>("SELECT reset_token FROM users", []), hash_token(&token));
}

#[tokio::test]
async fn resetten_logt_overal_uit_en_reset_limiter_remt_pogingen() {
    let t = klonkt(&[]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'ander', 'ander@klonkt.test', ?, 'member')",
        params![HASH],
    );
    t.exec(
        "INSERT INTO sessions (sid, expiresAt, data) VALUES ('s-u1', '2999-01-01T00:00:00Z', '{\"user\":{\"id\":\"u1\"}}'), ('s-u2', '2999-01-01T00:00:00Z', '{\"user\":{\"id\":\"u2\"}}')",
        [],
    );
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES ('h-u1', 'c1', 'u1', 'band', 'c2s'), ('h-u2', 'c1', 'u2', 'band', 'c2s')",
        [],
    );
    t.exec(
        "INSERT INTO oauth_codes (code, client_id, user_id, site_slug, redirect_uri, code_challenge, expires_at) VALUES ('c-u1', 'c1', 'u1', 'band', 'http://localhost', 'ch', '2999-01-01T00:00:00Z')",
        [],
    );
    t.exec("UPDATE users SET reset_token = ?, reset_token_expires = '2999-01-01T00:00:00.000Z' WHERE id = 'u1'", params![hash_token("een-echte")]);

    let r = apply(&t, "een-echte", "new_password=nieuwgeheim&confirm=nieuwgeheim").await;
    assert_eq!(r.status, 302);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sessions WHERE sid = 's-u1'", []), 0);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sessions WHERE sid = 's-u2'", []), 1);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM oauth_tokens WHERE user_id = 'u1'", []), 0);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM oauth_tokens WHERE user_id = 'u2'", []), 1);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM oauth_codes WHERE user_id = 'u1'", []), 0);

    // 10 toegestaan in het kwartier (1 al gedaan), daarna 429 op gewoon verzoek en 200 op htmx.
    for _ in 0..9 {
        assert_ne!(apply(&t, "nep", "new_password=nieuwgeheim&confirm=nieuwgeheim").await.status, 429);
    }
    let blocked = apply(&t, "nep", "new_password=nieuwgeheim&confirm=nieuwgeheim").await;
    assert_eq!(blocked.status, 429);
    assert!(blocked.body.contains("Te veel pogingen"), "{}", blocked.body);
    let htmx = t
        .send("POST", "/auth/reset/nep", &[FORM, ("hx-request", "true")], "new_password=nieuwgeheim&confirm=nieuwgeheim")
        .await;
    assert_eq!(htmx.status, 200);
    assert!(htmx.body.contains("Te veel pogingen"), "{}", htmx.body);
}
