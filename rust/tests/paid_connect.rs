//! Betaalde posts: de campagne koppelen met een knop (shaer-bfa8), uit
//! test/paid-owner-connect.test.js. De eigenaar typt alleen client id en
//! secret; token, campagne en pagina komen van een toestemming bij Patreon,
//! terug via dezelfde /paid/callback als de patrons. De uitwisseling zelf, met
//! een nagebootst Patreon, toetst `paid.rs`.

mod common;

use common::{FORM, HASH, TestApp, cookie};
use serde_json::{Map, json};

const PAID_SECRET: &str = "a-test-paid-secret-of-sufficient-length";

fn setup() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "https://test.example"), ("PAID_SECRET", PAID_SECRET), ("KLONKT_PREMIUM_ENABLED", "off")]);
    t.db.conn()
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES ('1', 'bart', 'b@t', '{HASH}', 'god');
             INSERT INTO users (id, username, email, password_hash, role) VALUES ('2', 'kijk', 'k@t', '{HASH}', 'kijker');
             INSERT INTO users (id, username, email, password_hash, role) VALUES ('3', 'ander', 'a@t', '{HASH}', 'god');
             INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('site-c', 'c', 'C', '1', 1);"
        ))
        .unwrap();
    t
}

async fn login(t: &TestApp, user: &str) -> String {
    let r = t.send("POST", "/auth/login", &[FORM, ("host", "test.example")], &format!("username={user}&password=geheim")).await;
    assert_eq!(r.status, 302, "{}", r.body);
    cookie(&r)
}

fn save(t: &TestApp, patch: klonkt::paid::OwnerConfigPatch) {
    klonkt::paid::save_owner_config(&t.db.conn().unwrap(), &t.cfg, "site-c", patch).unwrap();
}

fn patch() -> klonkt::paid::OwnerConfigPatch {
    klonkt::paid::OwnerConfigPatch {
        client_id: None,
        client_secret: None,
        campaign_id: None,
        access_token: None,
        refresh_token: None,
        token_exp: None,
        default_min_cents: None,
        patreon_url: None,
    }
}

fn config(t: &TestApp) -> klonkt::paid::OwnerConfig {
    klonkt::paid::get_owner_config(&t.db.conn().unwrap(), &t.cfg, "site-c").unwrap().unwrap()
}

fn owner_state(t: &TestApp, user: &str) -> String {
    let mut payload = Map::new();
    payload.insert("purpose".into(), json!("owner"));
    payload.insert("siteId".into(), json!("site-c"));
    payload.insert("user".into(), json!(user));
    common::enc(&klonkt::paid::sign_blob_cfg(&t.cfg, &payload, 600.0).unwrap())
}

#[tokio::test]
async fn koppelen_begint_alleen_bij_een_god_met_client_id_en_secret() {
    let t = setup();
    let kijker = login(&t, "kijk").await;
    let r = t.get_with("/admin/paid/connect", &[("cookie", &kijker), ("host", "test.example")]).await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (403, "God role required"), "een kijker mag kijken, niet koppelen");

    let god = login(&t, "bart").await;
    let r = t.get_with("/admin/paid/connect", &[("cookie", &god), ("host", "test.example")]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/admin/paid?fail=unconfigured")));

    save(&t, klonkt::paid::OwnerConfigPatch { client_id: Some("eigen-client".into()), client_secret: Some("s".into()), ..patch() });
    let r = t.get_with("/admin/paid/connect", &[("cookie", &god), ("host", "test.example")]).await;
    assert_eq!(r.status, 302);
    let to = url::Url::parse(r.header("location").unwrap()).unwrap();
    assert_eq!(format!("{}{}", to.origin().ascii_serialization(), to.path()), "https://www.patreon.com/oauth2/authorize");
    let q: std::collections::HashMap<String, String> = to.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "eigen-client");
    assert_eq!(q["redirect_uri"], "https://test.example/paid/callback", "dezelfde regel als voor patrons");
    assert_eq!(q["scope"], "identity campaigns");
    let key = klonkt::paid::key_for(Some(PAID_SECRET), &t.cfg.database_path).unwrap();
    let now = jiff::Timestamp::now().as_millisecond() as f64;
    let state = klonkt::paid::verify_blob_with(&key, &q["state"], now).unwrap();
    assert_eq!((state["purpose"].as_str(), state["siteId"].as_str(), state["user"].as_str()), (Some("owner"), Some("site-c"), Some("1")));
    let exp = state["exp"].as_f64().unwrap();
    assert!((exp - now / 1000.0 - 3600.0).abs() < 5.0, "een uur");
}

#[tokio::test]
async fn terug_van_patreon_alleen_dezelfde_god_en_weigeren_komt_terug() {
    let t = setup();
    save(&t, klonkt::paid::OwnerConfigPatch { client_id: Some("eigen-client".into()), client_secret: Some("s".into()), ..patch() });
    let state = owner_state(&t, "1");
    let ander = login(&t, "ander").await;
    let r = t.get_with(&format!("/paid/callback?code=x&state={state}"), &[("cookie", &ander), ("host", "test.example")]).await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (403, "God role required"), "een andere god met een uitgelekte state");
    let r = t.get_with(&format!("/paid/callback?code=x&state={state}"), &[("host", "test.example")]).await;
    assert_eq!(r.status, 403, "zonder sessie");

    let god = login(&t, "bart").await;
    let r = t.get_with(&format!("/paid/callback?error=access_denied&state={state}"), &[("cookie", &god), ("host", "test.example")]).await;
    assert_eq!(r.header("location"), Some("/admin/paid?fail=declined"));
    let r = t.get_with(&format!("/paid/callback?state={state}"), &[("cookie", &god), ("host", "test.example")]).await;
    assert_eq!(r.header("location"), Some("/admin/paid?fail=declined"), "geen code");
}

#[tokio::test]
async fn een_andere_client_id_opslaan_vergeet_het_token_van_de_vorige() {
    let t = setup();
    save(
        &t,
        klonkt::paid::OwnerConfigPatch {
            client_id: Some("eigen-client".into()),
            client_secret: Some("s".into()),
            access_token: Some("a".into()),
            refresh_token: Some("r".into()),
            campaign_id: Some("777".into()),
            ..patch()
        },
    );
    let god = login(&t, "bart").await;
    let post = |body: &'static str| {
        let god = god.clone();
        let t = &t;
        async move { t.send("POST", "/admin/paid", &[FORM, ("cookie", &god), ("host", "test.example")], body).await }
    };
    // Een getypt token of campagne-id telt niet meer.
    let r = post("client_id=eigen-client&default_min_eur=3&access_token=getypt&campaign_id=1").await;
    assert_eq!(r.header("location"), Some("/admin/paid?saved=1"));
    let c = config(&t);
    assert_eq!((c.access_token.as_deref(), c.campaign_id.as_deref(), c.default_min_cents), (Some("a"), Some("777"), 300));
    post("client_id=andere-client").await;
    let c = config(&t);
    assert_eq!(c.client_id.as_deref(), Some("andere-client"));
    assert_eq!((c.access_token, c.refresh_token, c.campaign_id, c.token_exp), (None, None, None, 0));
    assert_eq!(c.client_secret.as_deref(), Some("s"));
}

#[tokio::test]
async fn de_beheerpagina_heeft_de_knop_en_de_zinnen() {
    let t = setup();
    let god = login(&t, "bart").await;
    let get = |q: &'static str| {
        let (t, god) = (&t, god.clone());
        async move { t.get_with(&format!("/admin/paid{q}"), &[("cookie", &god), ("host", "test.example")]).await }
    };
    let r = get("").await;
    for veld in ["access_token", "refresh_token", "campaign_id"] {
        assert!(!r.body.contains(&format!("name=\"{veld}\"")), "{veld}");
    }
    assert!(r.body.contains("Sla eerst je client id en secret op. Daarna verschijnt"), "eerst configureren");

    save(&t, klonkt::paid::OwnerConfigPatch { client_id: Some("c".into()), client_secret: Some("s".into()), ..patch() });
    let r = get("?fail=no_campaign").await;
    assert!(r.body.contains(r#"<a class="btn btn-primary" href="/admin/paid/connect">Koppel met Patreon</a>"#), "{}", r.body);
    assert!(r.body.contains("Dit Patreon-account heeft geen eigen campagne."));
    let r = get("?fail=iets&connected=1").await;
    assert!(!r.body.contains("apaid.fail_"), "een onbekende code wordt geen zin");
    assert!(r.body.contains("Gekoppeld met je campagne."));
    save(&t, klonkt::paid::OwnerConfigPatch { access_token: Some("a".into()), campaign_id: Some("777".into()), ..patch() });
    assert!(get("").await.body.contains(r#"<a class="btn" href="/admin/paid/connect">Opnieuw koppelen</a>"#));
}

#[tokio::test]
async fn een_koppeling_bewaart_token_en_campagne_en_vergeet_de_vorige() {
    let t = setup();
    let got = |url: Option<&str>| klonkt::paid::OwnerConnect {
        access_token: "new-acc".into(),
        refresh_token: None,
        expires_in: 3600,
        campaign_id: "777".into(),
        campaign_url: url.map(str::to_owned),
    };
    save(&t, klonkt::paid::OwnerConfigPatch { client_id: Some("c".into()), client_secret: Some("s".into()), refresh_token: Some("oud".into()), ..patch() });
    klonkt::paid::store_owner_connect(&t.db.conn().unwrap(), &t.cfg, "site-c", got(Some("https://www.patreon.com/maker"))).unwrap();
    let c = config(&t);
    assert_eq!((c.access_token.as_deref(), c.refresh_token.as_deref(), c.campaign_id.as_deref()), (Some("new-acc"), None, Some("777")));
    assert_eq!(c.patreon_url.as_deref(), Some("https://www.patreon.com/maker"), "de pagina van de campagne");
    let now = jiff::Timestamp::now().as_second();
    assert!((c.token_exp - now - 3600).abs() < 5);

    // Een pagina die de eigenaar zelf gaf wint.
    save(&t, klonkt::paid::OwnerConfigPatch { patreon_url: Some(Some("https://patreon.com/eigen".into())), ..patch() });
    klonkt::paid::store_owner_connect(&t.db.conn().unwrap(), &t.cfg, "site-c", got(Some("https://www.patreon.com/maker"))).unwrap();
    assert_eq!(config(&t).patreon_url.as_deref(), Some("https://patreon.com/eigen"));
}
