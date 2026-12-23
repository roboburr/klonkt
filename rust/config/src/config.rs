//! Instellingen uit de omgeving, met dezelfde namen en standaarden als de
//! Node-server (src/server.js, src/config/features.js).
//!
//! Eén verschil in de vorm, niet in de betekenis: Node leest `process.env` op
//! het moment dat een route hem nodig heeft, deze server leest alles één keer bij
//! het opstarten. Wie een variabele verandert, herstart toch al.

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// `DATABASE_PATH`; standaard `storage/database.sqlite` vanaf de werkmap.
    pub database_path: PathBuf,
    /// `HOST`; standaard `0.0.0.0`, achter een proxy op dezelfde machine `127.0.0.1`.
    pub host: String,
    /// `PORT`; standaard 3000.
    pub port: u16,
    /// `PUBLIC_BASE_URL`, als hij gezet en niet leeg is.
    pub public_base_url: Option<String>,
    /// Alles behalve `NODE_ENV=production` is ontwikkeling, net als in Node.
    pub is_dev: bool,
    /// Eén proxy vertrouwen (X-Forwarded-Proto, X-Forwarded-For): in productie
    /// altijd, in ontwikkeling alleen met `TRUST_PROXY=1`.
    pub trust_proxy: bool,
    /// `KLONKT_MODE=pap`: de PAP-variant.
    pub pap: bool,
    /// `PAP_ENROLLMENT=off` zet aanmelden in PAP dicht.
    pub pap_enrollment: bool,
    /// `HSTS_STRICT=1`: includeSubDomains en preload erbij.
    pub hsts_strict: bool,
    /// De versie die nodeinfo noemt.
    pub version: String,
    /// `THEMES_DIR`: waar de lay-outpakketten staan. Node vond ze naast zijn
    /// eigen broncode (src/themes); een binary heeft geen broncode naast zich,
    /// dus standaard `src/themes` vanaf de werkmap, de wortel van de repo.
    pub themes_dir: PathBuf,
    /// `SESSION_SECRET`, als hij gezet en niet leeg is. Anders leest
    /// `session::resolve_secret` hem bij het starten uit
    /// `.session-secret` naast de database, of maakt hem daar aan.
    pub session_secret: Option<String>,
    /// `KLONKT_SETUP_CODE`: de instelcode die de beheerder zelf koos
    /// (`setup_code.rs`), zoals hij in de omgeving staat.
    pub setup_code: Option<String>,
    /// `KLONKT_DEFAULT_LANG`, in kleine letters: de taal van deze instantie
    /// als de bezoeker en de beheerder niets kozen.
    pub default_lang: String,
    /// De SMTP-instellingen uit de omgeving; wat in Beheer staat
    /// (`app_settings`), gaat voor. Zie `mail.rs`.
    pub smtp: SmtpEnv,
    /// De map met de templates (`templates/` naast Cargo.toml, of
    /// `KLONKT_TEMPLATES`). Zie `view.rs`.
    pub templates_dir: PathBuf,
    /// `audioEnabled()`: `KLONKT_AUDIO` is niet `off`.
    pub audio: bool,
    /// `premiumEnabled()`: `KLONKT_PREMIUM_ENABLED` is niet `off`.
    pub premium_enabled: bool,
    /// `AUDIO_PATH`: de map met de audiobestanden. Node nam anders
    /// `storage/audio` naast zijn broncode; hier vanaf de werkmap, de wortel
    /// van de repo (zoals `THEMES_DIR`).
    pub audio_path: PathBuf,
    /// `AVATAR_PATH`: de map met avatars (standaard `<media_path>/avatars`).
    pub avatar_path: PathBuf,
    /// `MEDIA_PATH`: de uploads achter `/media` (standaard `storage/media`).
    pub media_path: PathBuf,
    /// `VIDEO_PATH` (`VIDEO_ROOT` in paths.js): de eigen video's uit de
    /// webeditor (shaer-3y5a.1). Buiten de openbare mediamap, standaard `video`
    /// ernaast, zodat hij met `MEDIA_PATH` meeverhuist.
    pub video_path: PathBuf,
    /// `VIDEO_MAX_MB` en `VIDEO_SITE_MB` in bytes: een video, en alles van een
    /// site samen (standaard 2048 en 5120 MB).
    pub video_max_bytes: f64,
    pub video_site_bytes: f64,
    /// `REPLY_MEDIA_PATH`: uploads via `/ap/users/:slug/uploadMedia` (standaard `<media_path>/reply-media`).
    pub reply_media_path: PathBuf,
    /// De eigen css, js en fonts achter `/assets`. Node vond ze naast zijn
    /// broncode (src/assets); hier `ASSETS_DIR`, anders `src/assets` vanaf de
    /// werkmap, zoals `THEMES_DIR`.
    pub assets_dir: PathBuf,
    /// `buildRevision` uit BuildVersion.js: de commit waar deze code van is,
    /// voor de cache-buster op de assets en de versie in de footer. Gezet bij
    /// het starten ([`build_revision`]); in de toetsen leeg.
    pub revision: Option<String>,
    /// `AP_ALLOW_HOSTS`: komma-gescheiden lijst van precieze `host:port` paren
    /// die de SSRF-poort doorlaat (voor een testkudde op dezelfde machine).
    pub ap_allow_hosts: Vec<String>,
    /// `AP_SIG_MAX_SKEW_MIN` in milliseconden (standaard 60 minuten).
    pub ap_sig_max_skew_ms: i64,
    /// `KLONKT_SIGNER_GUARD`: `log` (standaard), `enforce` of `off`.
    pub signer_guard: SignerGuard,
    /// `KLONKT_HUB_URL`: standaard `https://hub.klonkt.com`.
    pub hub_url: String,
    /// `HERO_PATH`: de map met hub-hero-afbeeldingen (standaard `<media_path>/hero`).
    pub hero_path: PathBuf,
    /// `COVER_PATH`: de map met audio- en playlist-hoezen (standaard `<media_path>/audio-covers`).
    pub cover_path: PathBuf,
    /// `POST_IMAGES_PATH`: geüploade post-afbeeldingen (standaard `<media_path>/post-images`).
    pub post_images_path: PathBuf,
    /// `KLONKT_LICENSE_URL`: standaard `https://license.klonkt.com`.
    pub patreon_license_url: String,
    /// `PAID_SECRET`: geheim voor CryptoBox.
    pub paid_secret: Option<String>,
    /// `MUSICBRAINZ_CONTACT`: contactadres in MusicBrainz User-Agent.
    pub musicbrainz_contact: String,
    /// `VAPID_PUBLIC_KEY` en `VAPID_PRIVATE_KEY`: vaste VAPID-sleutels uit env.
    pub vapid_public_key: Option<String>,
    pub vapid_private_key: Option<String>,
    pub vapid_subject: Option<String>,
    /// `KLONKT_GIT_DIR`, `KLONKT_BRANCH`, `KLONKT_UPDATE_SCRIPT`: voor `/admin/updates`.
    pub git_dir: Option<PathBuf>,
    pub branch: Option<String>,
    pub update_script: Option<PathBuf>,
    /// `KLONKT_UPDATE_STATUS`: privé voortgangsbestand van een broncode-updater.
    pub update_status: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignerGuard {
    Log,
    Enforce,
    Off,
}

/// `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASS` en `SMTP_FROM`, leeg als
/// ze niet gezet zijn.
#[derive(Clone, Debug, Default)]
pub struct SmtpEnv {
    pub host: String,
    pub port: String,
    pub user: String,
    pub pass: String,
    pub from: String,
}

/// `mb(name, fallback)` uit VideoStore.js: een positief getal megabytes, in bytes.
fn megabytes(v: Option<String>, fallback: f64) -> f64 {
    let n = v.and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0).unwrap_or(fallback);
    n * 1024.0 * 1024.0
}

impl Config {
    pub fn from_env() -> Self {
        let mut cfg = Self::from_lookup(|k| std::env::var(k).ok());
        cfg.revision = build_revision();
        cfg
    }

    /// Bouw de instellingen uit een opzoekfunctie, zodat toetsen geen echte
    /// omgevingsvariabelen hoeven te zetten.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        // `process.env.X || standaard`: een lege waarde telt als niet gezet.
        let non_empty = |k: &str| get(k).filter(|v| !v.is_empty());
        let is_dev = get("NODE_ENV").as_deref() != Some("production");
        Config {
            database_path: non_empty("DATABASE_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("storage/database.sqlite")),
            host: non_empty("HOST").unwrap_or_else(|| "0.0.0.0".into()),
            port: non_empty("PORT").and_then(|p| p.parse().ok()).unwrap_or(3000),
            public_base_url: non_empty("PUBLIC_BASE_URL"),
            is_dev,
            trust_proxy: !is_dev || get("TRUST_PROXY").as_deref() == Some("1"),
            pap: get("KLONKT_MODE").as_deref() == Some("pap"),
            pap_enrollment: get("PAP_ENROLLMENT").as_deref() != Some("off"),
            hsts_strict: get("HSTS_STRICT").as_deref() == Some("1"),
            version: package_version(),
            themes_dir: non_empty("THEMES_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("src/themes")),
            session_secret: non_empty("SESSION_SECRET"),
            setup_code: non_empty("KLONKT_SETUP_CODE"),
            default_lang: get("KLONKT_DEFAULT_LANG").unwrap_or_default().to_lowercase(),
            templates_dir: non_empty("KLONKT_TEMPLATES")
                .map(PathBuf::from)
                .unwrap_or_else(|| application_root().join("rust/templates")),
            audio: get("KLONKT_AUDIO").unwrap_or_else(|| "on".into()).to_lowercase() != "off",
            premium_enabled: non_empty("KLONKT_PREMIUM_ENABLED").unwrap_or_else(|| "on".into()).to_lowercase() != "off",
            audio_path: non_empty("AUDIO_PATH").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("storage/audio")),
            avatar_path: non_empty("AVATAR_PATH").map(PathBuf::from).unwrap_or_else(|| {
                non_empty("MEDIA_PATH")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("./storage/media"))
                    .join("avatars")
            }),
            media_path: non_empty("MEDIA_PATH").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./storage/media")),
            video_path: non_empty("VIDEO_PATH").map(PathBuf::from).unwrap_or_else(|| {
                let media = non_empty("MEDIA_PATH").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./storage/media"));
                let media = std::path::absolute(&media).unwrap_or(media);
                media.parent().map_or_else(|| PathBuf::from("video"), |p| p.join("video"))
            }),
            video_max_bytes: megabytes(get("VIDEO_MAX_MB"), 2048.0),
            video_site_bytes: megabytes(get("VIDEO_SITE_MB"), 5120.0),
            reply_media_path: non_empty("REPLY_MEDIA_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    non_empty("MEDIA_PATH")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("./storage/media"))
                        .join("reply-media")
                }),
            assets_dir: non_empty("ASSETS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("src/assets")),
            revision: None,
            ap_allow_hosts: get("AP_ALLOW_HOSTS")
                .unwrap_or_default()
                .split(',')
                .map(|x| x.trim().to_ascii_lowercase())
                .filter(|x| !x.is_empty())
                .collect(),
            ap_sig_max_skew_ms: {
                let mins = get("AP_SIG_MAX_SKEW_MIN")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|&n| n.is_finite() && n != 0.0)
                    .unwrap_or(60.0);
                (mins * 60_000.0) as i64
            },
            signer_guard: match get("KLONKT_SIGNER_GUARD").as_deref().map(str::to_ascii_lowercase).as_deref() {
                Some("enforce") => SignerGuard::Enforce,
                Some("off") => SignerGuard::Off,
                _ => SignerGuard::Log,
            },
            hub_url: non_empty("KLONKT_HUB_URL")
                .unwrap_or_else(|| "https://hub.klonkt.com".into())
                .trim_end_matches('/')
                .to_owned(),
            hero_path: non_empty("HERO_PATH").map(PathBuf::from).unwrap_or_else(|| {
                non_empty("MEDIA_PATH")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("./storage/media"))
                    .join("hero")
            }),
            cover_path: non_empty("COVER_PATH").map(PathBuf::from).unwrap_or_else(|| {
                non_empty("MEDIA_PATH")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("./storage/media"))
                    .join("audio-covers")
            }),
            post_images_path: non_empty("POST_IMAGES_PATH").map(PathBuf::from).unwrap_or_else(|| {
                non_empty("MEDIA_PATH")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("./storage/media"))
                    .join("post-images")
            }),
            patreon_license_url: non_empty("KLONKT_LICENSE_URL")
                .unwrap_or_else(|| "https://license.klonkt.com".into())
                .trim_end_matches('/')
                .to_owned(),
            paid_secret: non_empty("PAID_SECRET"),
            musicbrainz_contact: get("MUSICBRAINZ_CONTACT").unwrap_or_default().trim().to_owned(),
            vapid_public_key: non_empty("VAPID_PUBLIC_KEY"),
            vapid_private_key: non_empty("VAPID_PRIVATE_KEY"),
            vapid_subject: non_empty("VAPID_SUBJECT"),
            git_dir: non_empty("KLONKT_GIT_DIR").map(PathBuf::from),
            branch: non_empty("KLONKT_BRANCH"),
            update_script: non_empty("KLONKT_UPDATE_SCRIPT").map(PathBuf::from),
            update_status: non_empty("KLONKT_UPDATE_STATUS").map(PathBuf::from),
            smtp: SmtpEnv {
                host: get("SMTP_HOST").unwrap_or_default(),
                port: get("SMTP_PORT").unwrap_or_default(),
                user: get("SMTP_USER").unwrap_or_default(),
                pass: get("SMTP_PASS").unwrap_or_default(),
                from: get("SMTP_FROM").unwrap_or_default(),
            },
        }
    }
}

/// De installatiemap, met de runtimebestanden. In een lokale build kan de
/// testserver vanuit een tijdelijke werkmap draaien; dan gebruiken we de bronmap.
pub fn application_root() -> PathBuf {
    std::env::current_dir()
        .ok()
        .filter(|dir| dir.join("package.json").is_file() && dir.join("src/assets").is_dir())
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")))
}

/// `readBuildRevision()`: in een checkout de commit van `git rev-parse HEAD`,
/// anders de hash in `.klonkt-version`; alleen als het een hash is. De wortel
/// is die van de repo (naast `rust/`), waar Node hem ook zocht.
pub fn build_revision() -> Option<String> {
    let root = application_root();
    let hash = |v: &str| {
        let v = v.trim();
        (v.len() >= 7 && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_owned())
    };
    if root.join(".git").exists() {
        let out = std::process::Command::new("git")
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(&root)
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        return out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()).as_deref().and_then(hash);
    }
    std::fs::read_to_string(root.join(".klonkt-version")).ok().as_deref().and_then(hash)
}

/// De versie uit package.json wordt bij het starten gelezen. Alleen een nieuw
/// versienummer vraagt zo geen hercompilatie van de gedeelde kern.
pub fn package_version() -> String {
    std::fs::read_to_string(application_root().join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|v| v.get("version")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "1.0.0".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> =
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn standaarden_zijn_die_van_node() {
        let c = cfg(&[]);
        assert_eq!(c.port, 3000);
        assert_eq!(c.host, "0.0.0.0");
        assert!(c.is_dev);
        assert!(!c.trust_proxy, "kaal op een poort vertrouwt geen X-Forwarded-*");
        assert!(!c.pap);
        assert_eq!(c.database_path, PathBuf::from("storage/database.sqlite"));
        assert_eq!(c.public_base_url, None);
    }

    #[test]
    fn productie_vertrouwt_de_proxy_en_lege_waarden_tellen_niet() {
        let c = cfg(&[("NODE_ENV", "production"), ("PUBLIC_BASE_URL", ""), ("PORT", "")]);
        assert!(!c.is_dev);
        assert!(c.trust_proxy);
        assert_eq!(c.public_base_url, None);
        assert_eq!(c.port, 3000);
        assert!(cfg(&[("TRUST_PROXY", "1")]).trust_proxy);
    }

    #[test]
    fn de_versie_komt_uit_package_json() {
        assert!(!package_version().is_empty());
    }
}
