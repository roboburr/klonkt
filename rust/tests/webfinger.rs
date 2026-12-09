//! WebFinger en host-meta tegen het echte schema. De gevallen komen uit
//! test/webfinger-bare-host.test.js, test/webfinger-hostmeta.test.js en
//! test/webfinger-did.test.js van de Node-server, plus wat Node impliciet deed.

mod common;

use common::{TestApp, enc};
use klonkt::identity_proof as ip;
use rusqlite::params;
use serde_json::{Map, Value, json};

const BASE: &str = "https://test.example";

/// De Klonkt uit webfinger-bare-host: `kid` is de hoofdsite, `oma` een tweede.
fn kid_en_oma() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", BASE)]);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    t.site("s2", "oma", false, "2026-06-01 00:00:00");
    t
}

async fn finger(t: &TestApp, resource: &str) -> common::TestResponse {
    t.get(&format!("/.well-known/webfinger?resource={}", enc(resource))).await
}

fn actor_of(body: &Value) -> String {
    body["links"].as_array().unwrap().iter().find(|l| l["rel"] == "self").unwrap()["href"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn een_gewone_handle_vindt_zijn_site() {
    let t = kid_en_oma();
    let r = finger(&t, "acct:oma@test.example").await;
    assert_eq!(r.status, 200);
    assert_eq!(actor_of(&r.json()), "https://test.example/ap/users/oma", "een genoemde slug wint van de hoofdsite");
}

#[tokio::test]
async fn het_antwoord_is_dat_van_node_byte_voor_byte() {
    let t = kid_en_oma();
    let r = finger(&t, "acct:oma@test.example").await;
    assert_eq!(r.header("content-type"), Some("application/jrd+json; charset=utf-8"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=300"));
    assert_eq!(
        r.body,
        r#"{"subject":"acct:oma@test.example","aliases":["https://test.example/ap/users/oma","https://test.example/user/oma"],"links":[{"rel":"self","type":"application/activity+json","href":"https://test.example/ap/users/oma"},{"rel":"http://webfinger.net/rel/profile-page","type":"text/html","href":"https://test.example/user/oma"},{"rel":"http://purl.org/openwebauth/v1#redirect","href":"https://test.example/magic"}]}"#
    );
    let kid = finger(&t, "acct:kid@test.example").await.json();
    assert_eq!(kid["aliases"][1], "https://test.example/", "het profiel van de hoofdsite is de wortel");
}

#[tokio::test]
async fn een_kale_host_is_de_hoofdactor() {
    let t = kid_en_oma();
    let r = finger(&t, "acct:test.example@test.example").await;
    assert_eq!(r.status, 200, "de kale host is een geldig adres, geen 404");
    assert_eq!(actor_of(&r.json()), "https://test.example/ap/users/kid", "en hij betekent de HOOFDsite");
}

#[tokio::test]
async fn unicode_en_punycode_vinden_dezelfde_ward() {
    let t = kid_en_oma();
    let unicode = t.restart(&[("PUBLIC_BASE_URL", "https://🩵.is.wildenvrij.nl")]);
    let punycode = t.restart(&[("PUBLIC_BASE_URL", "https://xn--zz9h.is.wildenvrij.nl")]);

    let typed = finger(&unicode, "acct:🩵.is.wildenvrij.nl@🩵.is.wildenvrij.nl").await;
    let pasted = finger(&unicode, "acct:xn--zz9h.is.wildenvrij.nl@xn--zz9h.is.wildenvrij.nl").await;
    assert_eq!(typed.status, 200, "met de hand getypt: de emoji-host");
    assert_eq!(pasted.status, 200, "als URL geplakt: de client punycodeerde al");
    assert_eq!(actor_of(&typed.json()), actor_of(&pasted.json()), "beide spellingen zijn dezelfde Ward");

    let ascii = finger(&punycode, "acct:🩵.is.wildenvrij.nl@🩵.is.wildenvrij.nl").await;
    assert_eq!(ascii.status, 200, "PUBLIC_BASE_URL mag ook op beide manieren geschreven zijn");
    assert_eq!(
        typed.json()["subject"],
        "acct:kid@xn--zz9h.is.wildenvrij.nl",
        "het subject is de canonieke vorm, nooit de alias waar naar gevraagd werd"
    );
}

#[tokio::test]
async fn een_kale_host_werkt_ook_zonder_vlag_op_een_site() {
    let t = kid_en_oma();
    t.exec("UPDATE sites SET is_primary = 0", []);
    let r = finger(&t, "acct:test.example@test.example").await;
    assert_eq!(r.status, 200, "een instance zonder vlag is nog steeds vindbaar");
    assert_eq!(actor_of(&r.json()), "https://test.example/ap/users/kid", "terugval naar de oudste site");
}

#[tokio::test]
async fn missers_blijven_missers() {
    let t = kid_en_oma();
    assert_eq!(finger(&t, "acct:nobody@test.example").await.status, 404, "geen terugval voor een tikfout");
    assert_eq!(finger(&t, "acct:elders.example@elders.example").await.status, 404, "alleen onze eigen host");
    let r = finger(&t, "https://test.example/ap/users/kid").await;
    assert_eq!(r.status, 400, "de actor-URI blijft een 400");
    assert_eq!(r.body, "bad resource");
    assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!(finger(&t, "kaas").await.status, 400);
    assert_eq!(finger(&t, "").await.status, 400);
    assert_eq!(t.get("/.well-known/webfinger").await.status, 400, "zonder resource");
    let weg = finger(&t, "acct:bestaatniet@test.example").await;
    assert_eq!((weg.body.as_str(), weg.header("content-type")), ("", None), "een 404 is een lege end()");
}

#[tokio::test]
async fn zonder_acct_en_met_apenstaartje_geeft_hetzelfde_canonieke_antwoord() {
    let t = kid_en_oma();
    for r in ["oma@test.example", "@oma@test.example", "  acct:oma@test.example  "] {
        let res = finger(&t, r).await;
        assert_eq!(res.status, 200, "{r}");
        assert_eq!(res.json()["subject"], "acct:oma@test.example", "{r}");
    }
}

#[tokio::test]
async fn een_besloten_site_bestaat_niet_voor_de_federatie() {
    let t = kid_en_oma();
    t.exec("UPDATE sites SET is_public = 0 WHERE slug = 'oma'", []);
    assert_eq!(finger(&t, "acct:oma@test.example").await.status, 404);
}

#[tokio::test]
async fn de_wortel_van_de_server_wijst_het_token_endpoint_aan() {
    let t = kid_en_oma();
    let r = finger(&t, "https://test.example/").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("public, max-age=300"));
    assert_eq!(
        r.body,
        r#"{"subject":"https://test.example/","links":[{"rel":"http://purl.org/openwebauth/v1","href":"https://test.example/owa/token"}]}"#
    );
    assert_eq!(finger(&t, "https://elders.example/").await.status, 400, "een andere wortel is gewoon een URL");
}

#[tokio::test]
async fn zonder_public_base_url_komt_de_basis_uit_het_verzoek() {
    let t = TestApp::new(&[]);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    let r = t
        .get_with("/.well-known/webfinger?resource=acct:kid@klonkt.example", &[("host", "klonkt.example:3050")])
        .await;
    let body = r.json();
    assert_eq!(body["subject"], "acct:kid@klonkt.example:3050");
    assert_eq!(actor_of(&body), "http://klonkt.example:3050/ap/users/kid");

    // Achter een vertrouwde proxy telt X-Forwarded-Proto.
    let prod = t.restart(&[("NODE_ENV", "production")]);
    let r = prod
        .get_with(
            "/.well-known/webfinger?resource=acct:kid@klonkt.example",
            &[("host", "klonkt.example"), ("x-forwarded-proto", "https")],
        )
        .await;
    assert_eq!(actor_of(&r.json()), "https://klonkt.example/ap/users/kid");
}

#[tokio::test]
async fn pap_noemt_alleen_de_actor_en_cachet_niet() {
    let t = kid_en_oma();
    let pap = t.restart(&[("PUBLIC_BASE_URL", BASE), ("KLONKT_MODE", "pap")]);
    let r = finger(&pap, "acct:oma@test.example").await;
    assert_eq!(r.header("cache-control"), Some("public, no-cache"));
    let body = r.json();
    assert_eq!(body["aliases"], json!(["https://test.example/ap/users/oma"]));
    assert_eq!(body["links"].as_array().unwrap().len(), 2, "geen profielpagina in PAP");
    let mis = finger(&pap, "acct:nobody@test.example").await;
    assert_eq!(mis.header("cache-control"), Some("no-store"));

    // Een geschorste eigenaar maakt zijn site onvindbaar.
    pap.exec("UPDATE users SET pap_suspended_at = '2026-12-01' WHERE id = 'u1'", []);
    assert_eq!(finger(&pap, "acct:oma@test.example").await.status, 404);
    assert_eq!(finger(&t, "acct:oma@test.example").await.status, 200, "buiten PAP telt schorsing niet");
}

// ── did:key (FEP-c390) ────────────────────────────────────────────────

fn seed(n: u8) -> [u8; 32] {
    [n; 32]
}

fn did(n: u8) -> String {
    ip::did_key_from_public_key(&ip::public_key_from_seed(&seed(n)))
}

fn actor(slug: &str) -> String {
    format!("{BASE}/ap/users/{slug}")
}

fn verklaring(n: u8, slug: &str) -> Value {
    let d = did(n);
    let doc: Map<String, Value> = json!({
        "@context": ip::STATEMENT_CONTEXT,
        "type": "VerifiableIdentityStatement",
        "subject": d,
        "alsoKnownAs": actor(slug),
    })
    .as_object()
    .unwrap()
    .clone();
    let opts: Map<String, Value> = json!({
        "created": "2026-10-24T10:00:00Z",
        "verificationMethod": d,
        "proofPurpose": "assertionMethod",
    })
    .as_object()
    .unwrap()
    .clone();
    ip::sign_eddsa_jcs_2022(&doc, &seed(n), opts)
}

/// De Klonkt uit webfinger-did: `oud` en `nieuw` dragen dezelfde sleutel (een
/// verhuizing), `besloten` is niet openbaar, `leent` draagt een verklaring die
/// voor `oud` is.
fn met_sleutels() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", BASE)]);
    t.user("u1", "god");
    let site = |id: &str, slug: &str, proofs: Value, public: i64| {
        t.exec(
            "INSERT INTO sites (id, slug, title, owner_id, is_public, is_primary, identity_proofs) VALUES (?,?,?,?,?,?,?)",
            params![id, slug, slug, "u1", public, (id == "s1") as i64, proofs.to_string()],
        );
    };
    site("s1", "oud", json!([verklaring(7, "oud")]), 1);
    site("s2", "nieuw", json!([verklaring(7, "nieuw")]), 1);
    site("s3", "besloten", json!([verklaring(9, "besloten")]), 0);
    site("s4", "leent", json!([verklaring(7, "oud")]), 1);
    t
}

#[tokio::test]
async fn een_gekoppelde_sleutel_vindt_zijn_accounts_oud_en_nieuw() {
    let t = met_sleutels();
    let r = finger(&t, &did(7)).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("application/jrd+json; charset=utf-8"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=60"));
    let jrd = r.json();
    assert_eq!(jrd["subject"], did(7));
    let hrefs: Vec<&str> = jrd["links"].as_array().unwrap().iter().map(|l| l["href"].as_str().unwrap()).collect();
    assert_eq!(hrefs, [actor("nieuw"), actor("oud")]);
    assert_eq!(jrd["aliases"], json!([actor("nieuw"), actor("oud")]));
    assert!(jrd["links"].as_array().unwrap().iter().all(|l| l["rel"] == "self" && l["type"] == "application/activity+json"));
}

#[tokio::test]
async fn een_losse_of_besloten_sleutel_is_er_niet() {
    let t = met_sleutels();
    assert_eq!(finger(&t, &did(1)).await.status, 404);
    assert_eq!(finger(&t, &did(9)).await.status, 404, "besloten sites tellen niet mee, net als bij acct:");
}

#[tokio::test]
async fn een_verklaring_die_niet_meer_klopt_telt_niet() {
    let t = met_sleutels();
    let mut geknoeid = verklaring(7, "oud");
    geknoeid["proof"]["created"] = "2030-01-01T00:00:00Z".into();
    t.exec("UPDATE sites SET identity_proofs = ? WHERE id = 's1'", params![json!([geknoeid]).to_string()]);
    let jrd = finger(&t, &did(7)).await.json();
    assert_eq!(jrd["aliases"], json!([actor("nieuw")]));
}

#[tokio::test]
async fn geen_did_key_is_geen_did_vraag() {
    let t = met_sleutels();
    assert_eq!(finger(&t, "did:key:zNietBase58!!").await.status, 400);
    let r = finger(&t, "acct:oud@test.example").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["subject"], "acct:oud@test.example");
}

// ── host-meta ────────────────────────────────────────────────────────

#[tokio::test]
async fn host_meta_wijst_naar_de_webfinger_sjabloon() {
    let t = kid_en_oma();
    let r = t.get("/.well-known/host-meta").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("application/xrd+xml; charset=utf-8"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=86400"));
    assert_eq!(
        r.body,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<XRD xmlns=\"http://docs.oasis-open.org/ns/xri/xrd-1.0\">\n  <Link rel=\"lrdd\" template=\"https://test.example/.well-known/webfinger?resource={uri}\"/>\n</XRD>"
    );
    let j = t.get("/.well-known/host-meta.json").await;
    assert_eq!(j.header("content-type"), Some("application/jrd+json; charset=utf-8"));
    assert_eq!(j.json(), json!({ "links": [{ "rel": "lrdd", "template": "https://test.example/.well-known/webfinger?resource={uri}" }] }));
}
