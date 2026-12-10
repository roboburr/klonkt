//! Mail versturen, uit config/mailer.js (nodemailer). Nu alleen voor de
//! resetlink; de nieuwsbrief en meldingen komen met hun routes.
//!
//! De instellingen staan in Beheer (`app_settings`: `smtp_host`, `smtp_port`,
//! `smtp_user`, `smtp_pass`, `smtp_from`), en anders in de omgeving. Zonder
//! host, gebruiker en wachtwoord gaat er niets weg.
//!
//! Zoals nodemailer: poort 465 is meteen TLS, elke andere poort begint
//! onversleuteld en schakelt over op STARTTLS als de server dat aanbiedt.
//! Eén verbinding per mail, geen pool. De EHLO-naam is de hostnaam van de
//! machine als die een punt heeft, anders `[127.0.0.1]`.

use std::net::Ipv4Addr;
use std::time::Duration;

use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use rusqlite::Connection;

use crate::config::SmtpEnv;
use crate::{js, settings};

/// `cfg()` uit config/mailer.js.
#[derive(Clone, Debug)]
pub struct MailConfig {
    pub host: String,
    /// `parseInt(...) || 587`: wat er staat, ook als het geen poort is (dan
    /// mislukt het versturen, zoals in Node).
    pub port: f64,
    pub user: String,
    pub pass: String,
    pub from: String,
}

/// Wat een mail is.
pub struct Mail<'a> {
    pub to: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    pub html: &'a str,
}

/// De instellingen: Beheer eerst, dan de omgeving.
pub fn config(conn: &Connection, env: &SmtpEnv) -> rusqlite::Result<MailConfig> {
    let pick = |key: &str, env: &str| -> rusqlite::Result<String> {
        let set = settings::get(conn, key, "")?;
        Ok(if set.is_empty() { env.to_owned() } else { set })
    };
    let host = pick("smtp_host", &env.host)?;
    let port_text = pick("smtp_port", &env.port)?;
    let port = js::parse_int(if port_text.is_empty() { "587" } else { &port_text });
    let user = pick("smtp_user", &env.user)?;
    let pass = pick("smtp_pass", &env.pass)?;
    let from = pick("smtp_from", &env.from)?;
    Ok(MailConfig {
        host,
        port: if port.is_nan() || port == 0.0 { 587.0 } else { port },
        from: if from.is_empty() { user.clone() } else { from },
        user,
        pass,
    })
}

impl MailConfig {
    /// `mailerConfigured()`.
    pub fn configured(&self) -> bool {
        !self.host.is_empty() && !self.user.is_empty() && !self.pass.is_empty()
    }
}

/// De naam bij EHLO, zoals nodemailer hem koos (`_getHostname`).
fn hello_name() -> ClientId {
    let name = match ClientId::default() {
        ClientId::Domain(d) => d,
        _ => String::new(),
    };
    if !name.contains('.') {
        return ClientId::Ipv4(Ipv4Addr::LOCALHOST);
    }
    match name.parse::<Ipv4Addr>() {
        Ok(ip) => ClientId::Ipv4(ip),
        Err(_) => ClientId::Domain(name),
    }
}

/// `_normalizeAddress` van nodemailer: het domein in kleine letters en als
/// punycode, in de envelop en in de header. `Fan@Band.NL` gaat zo naar
/// `Fan@band.nl`.
fn normalize_address(address: &str) -> String {
    let Some(at) = address.rfind('@') else { return address.to_owned() };
    let domain = address[at + 1..].to_lowercase();
    let ascii = match url::Host::parse(&domain) {
        Ok(url::Host::Domain(d)) => d,
        _ => domain,
    };
    format!("{}@{ascii}", &address[..at])
}

/// `sendMail({ to, subject, text, html })`: tekst en HTML als alternatieven.
pub async fn send(c: &MailConfig, mail: Mail<'_>) -> Result<(), String> {
    if !c.configured() {
        return Err("SMTP not configured".into());
    }
    if c.port.fract() != 0.0 || !(0.0..65536.0).contains(&c.port) {
        return Err(format!("Port should be >= 0 and < 65536. Received {}.", js::number_to_string(c.port)));
    }
    let port = c.port as u16;
    let from: Mailbox = c.from.parse().map_err(|e| format!("afzender {:?}: {e}", c.from))?;
    let to = normalize_address(mail.to);
    let to: Mailbox = to.parse().map_err(|e| format!("ontvanger {to:?}: {e}"))?;
    let message = Message::builder()
        .from(from)
        .to(to)
        .subject(mail.subject)
        .multipart(MultiPart::alternative_plain_html(mail.text.to_owned(), mail.html.to_owned()))
        .map_err(|e| e.to_string())?;
    let params = TlsParameters::new(c.host.clone()).map_err(|e| e.to_string())?;
    let tls = if port == 465 { Tls::Wrapper(params) } else { Tls::Opportunistic(params) };
    let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(c.host.as_str())
        .port(port)
        .tls(tls)
        .credentials(Credentials::new(c.user.clone(), c.pass.clone()))
        .hello_name(hello_name())
        .timeout(Some(Duration::from_secs(120)))
        .build();
    transport.send(message).await.map(|_| ()).map_err(|e| e.to_string())
}
