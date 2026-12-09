//! Identiteitsbewijzen (FEP-c390), overgezet uit src/services/IdentityProof.js.
//!
//! Een sleutel die niet op deze server staat ondertekent de verklaring
//! "did:key:... is ook <deze actor>". De server ondertekent niets; hij loopt de
//! verklaring na. De cryptografie is Data Integrity met eddsa-jcs-2022 (W3C
//! vc-di-eddsa), getoetst tegen de testvectoren uit B.3 van die specificatie,
//! dezelfde als de Node-toetsen.
//!
//! Puur, zonder database: de regels zijn te toetsen zonder server.

use std::sync::LazyLock;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::js;

const ED25519_PUB: [u8; 2] = [0xed, 0x01];
const ED25519_PRIV: [u8; 2] = [0x80, 0x26];

/// Groter dan dit is geen identiteitsverklaring meer maar iets anders.
pub const MAX_STATEMENT_BYTES: usize = 4096;

/// De contexten die een verklaring zelf draagt.
pub const STATEMENT_CONTEXT: [&str; 4] = [
    "https://www.w3.org/ns/activitystreams",
    "https://www.w3.org/ns/did/v1",
    "https://w3id.org/security/data-integrity/v1",
    "https://w3id.org/fep/c390",
];

// ── base58btc (Bitcoin-alfabet) ──────────────────────────────────────

pub fn base58_encode(bytes: &[u8]) -> String {
    bs58::encode(bytes).into_string()
}

/// `None` bij een teken buiten het alfabet.
pub fn base58_decode(s: &str) -> Option<Vec<u8>> {
    bs58::decode(s).into_vec().ok()
}

// ── did:key voor Ed25519 ─────────────────────────────────────────────

pub fn did_key_from_public_key(raw: &[u8; 32]) -> String {
    let mut b = ED25519_PUB.to_vec();
    b.extend_from_slice(raw);
    format!("did:key:z{}", base58_encode(&b))
}

static DID_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^did:key:z([1-9A-HJ-NP-Za-km-z]+)$").unwrap());

/// De ruwe publieke sleutel achter een did:key, of `None` als het geen
/// Ed25519-did:key is.
pub fn public_key_from_did_key(did: &str) -> Option<[u8; 32]> {
    let m = DID_KEY.captures(did)?;
    let b = base58_decode(&m[1])?;
    if b.len() != 34 || b[..2] != ED25519_PUB {
        return None;
    }
    b[2..].try_into().ok()
}

/// Een multibase-geheime-sleutel (z3u2...) naar zijn zaad van 32 bytes. Voor de toetsen.
pub fn seed_from_secret_key_multibase(mb: &str) -> Option<[u8; 32]> {
    let b = base58_decode(mb.strip_prefix('z')?)?;
    if b.len() != 34 || b[..2] != ED25519_PRIV {
        return None;
    }
    b[2..].try_into().ok()
}

/// De publieke sleutel bij een zaad van 32 bytes.
pub fn public_key_from_seed(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

// ── eddsa-jcs-2022 ───────────────────────────────────────────────────

/// De 64 bytes die ondertekend worden: hash(proofConfig) || hash(document).
pub fn hash_data(proof_config: &Value, unsecured: &Value) -> [u8; 64] {
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(&Sha256::digest(js::jcs(proof_config).as_bytes()));
    out[32..].copy_from_slice(&Sha256::digest(js::jcs(unsecured).as_bytes()));
    out
}

/// Onderteken een document (vc-di-eddsa 3.3.1). De server doet dit nooit voor
/// een identiteitsbewijs; het staat hier voor de toetsen en om de andere kant te
/// kunnen nabootsen. `options` zijn de proof-velden (created, verificationMethod,
/// proofPurpose).
pub fn sign_eddsa_jcs_2022(unsecured: &Map<String, Value>, seed: &[u8; 32], options: Map<String, Value>) -> Value {
    let mut proof_config = options;
    proof_config.insert("type".into(), "DataIntegrityProof".into());
    proof_config.insert("cryptosuite".into(), "eddsa-jcs-2022".into());
    if let Some(ctx) = unsecured.get("@context") {
        proof_config.insert("@context".into(), ctx.clone());
    }
    let unsecured_v = Value::Object(unsecured.clone());
    let sig = SigningKey::from_bytes(seed).sign(&hash_data(&Value::Object(proof_config.clone()), &unsecured_v));
    let mut proof = proof_config;
    proof.insert("proofValue".into(), format!("z{}", base58_encode(&sig.to_bytes())).into());
    let mut secured = unsecured.clone();
    secured.insert("proof".into(), Value::Object(proof));
    Value::Object(secured)
}

/// `[].concat(x)`: een array wordt zijn elementen, al het andere één element.
fn concat(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        x => vec![x],
    }
}

/// Controleer een ondertekend document (vc-di-eddsa 3.3.2) met een ruwe publieke
/// sleutel. Geeft true of false, nooit een paniek voor kwade invoer.
pub fn verify_eddsa_jcs_2022(secured: &Value, public_key_raw: &[u8; 32]) -> bool {
    let Some(doc) = secured.as_object() else { return false };
    let mut unsecured = doc.clone();
    let Some(Value::Object(proof)) = unsecured.shift_remove("proof") else { return false };
    if proof.get("type") != Some(&Value::from("DataIntegrityProof"))
        || proof.get("cryptosuite") != Some(&Value::from("eddsa-jcs-2022"))
    {
        return false;
    }
    let mut proof_options = proof;
    let Some(Value::String(proof_value)) = proof_options.shift_remove("proofValue") else { return false };
    let Some(encoded) = proof_value.strip_prefix('z') else { return false };
    // "If proofOptions.@context exists": het document moet met precies die
    // contexten beginnen, in die volgorde, en krijgt ze dan voor het hashen.
    if let Some(pctx) = proof_options.get("@context") {
        let pc = concat(pctx);
        let dc = match unsecured.get("@context") {
            None | Some(Value::Null) => vec![],
            Some(d) => concat(d),
        };
        // In JS gooit jcs(undefined) als het document korter is; dat wordt false.
        if pc.len() > dc.len() || pc.iter().zip(&dc).any(|(c, d)| js::jcs(c) != js::jcs(d)) {
            return false;
        }
        unsecured.insert("@context".into(), pctx.clone());
    }
    let Some(sig) = base58_decode(encoded) else { return false };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else { return false };
    let Ok(key) = VerifyingKey::from_bytes(public_key_raw) else { return false };
    let data = hash_data(&Value::Object(proof_options), &Value::Object(unsecured));
    key.verify(&data, &Signature::from_bytes(&sig)).is_ok()
}

// ── FEP-c390: de verklaring ──────────────────────────────────────────

/// Is dit een geldige verklaring voor deze actor? `Ok(subject)` of de regel uit
/// FEP-c390 die hem weigerde, in de volgorde van die FEP.
pub fn check_statement(stmt: &Value, actor_id: &str) -> Result<String, &'static str> {
    let Some(obj) = stmt.as_object() else { return Err("not_an_object") };
    if js::stringify(stmt).len() > MAX_STATEMENT_BYTES {
        return Err("too_large");
    }
    if obj.get("type") != Some(&Value::from("VerifiableIdentityStatement")) {
        return Err("wrong_type");
    }
    if obj.get("alsoKnownAs").and_then(Value::as_str) != Some(actor_id) {
        return Err("alsoKnownAs_is_not_this_actor");
    }
    let subject = obj.get("subject").and_then(Value::as_str).unwrap_or("");
    let Some(raw) = public_key_from_did_key(subject) else {
        return Err("subject_is_not_an_ed25519_did_key");
    };
    // In JS is een array ook `typeof 'object'`; die valt pas bij de volgende regel af.
    let empty = Map::new();
    let proof = match obj.get("proof") {
        Some(Value::Object(p)) => p,
        Some(Value::Array(_)) => &empty,
        _ => return Err("no_proof"),
    };
    // c390: "verificationMethod MUST match subject". Precies, zonder #-fragment.
    if proof.get("verificationMethod").and_then(Value::as_str) != Some(subject) {
        return Err("verificationMethod_is_not_subject");
    }
    if proof.get("proofPurpose").and_then(Value::as_str) != Some("assertionMethod") {
        return Err("wrong_proofPurpose");
    }
    if !verify_eddsa_jcs_2022(stmt, &raw) {
        return Err("bad_signature");
    }
    Ok(subject.to_owned())
}

/// De bewijzen zoals ze in `sites.identity_proofs` staan: een JSON-array, of
/// niets. Alles wat geen array is, telt als leeg (readProofs in activitypub.js).
pub fn read_proofs(column: Option<&str>) -> Vec<Value> {
    match column.filter(|s| !s.is_empty()).map(serde_json::from_str::<Value>) {
        Some(Ok(Value::Array(a))) => a,
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // De W3C-testvector (vc-di-eddsa, B.3), dezelfde als test/identity-proofs.test.js.
    const W3C_SECRET: &str = "z3u2en7t5LR2WtQH5PfFqMqwVHBeXouLzo6haApm8XHqvjxq";
    const W3C_DID: &str = "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2";

    fn w3c_doc() -> Map<String, Value> {
        json!({
            "@context": ["https://www.w3.org/ns/credentials/v2", "https://www.w3.org/ns/credentials/examples/v2"],
            "id": "urn:uuid:58172aac-d8ba-11ed-83dd-0b3aef56cc33",
            "type": ["VerifiableCredential", "AlumniCredential"],
            "name": "Alumni Credential",
            "description": "A minimum viable example of an Alumni Credential.",
            "issuer": "https://vc.example/issuers/5678",
            "validFrom": "2023-01-01T00:00:00Z",
            "credentialSubject": { "id": "did:example:abcdefgh", "alumniOf": "The School of Examples" },
        })
        .as_object()
        .unwrap()
        .clone()
    }

    fn seed() -> [u8; 32] {
        seed_from_secret_key_multibase(W3C_SECRET).unwrap()
    }

    fn opts(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), Value::from(*v))).collect()
    }

    #[test]
    fn w3c_de_sleutel_geeft_de_did_key_uit_de_specificatie() {
        assert_eq!(did_key_from_public_key(&public_key_from_seed(&seed())), W3C_DID);
    }

    #[test]
    fn w3c_de_canonieke_vorm_en_zijn_hash_zijn_die_uit_voorbeeld_31_en_32() {
        let canon = js::jcs(&Value::Object(w3c_doc()));
        assert_eq!(
            canon,
            r#"{"@context":["https://www.w3.org/ns/credentials/v2","https://www.w3.org/ns/credentials/examples/v2"],"credentialSubject":{"alumniOf":"The School of Examples","id":"did:example:abcdefgh"},"description":"A minimum viable example of an Alumni Credential.","id":"urn:uuid:58172aac-d8ba-11ed-83dd-0b3aef56cc33","issuer":"https://vc.example/issuers/5678","name":"Alumni Credential","type":["VerifiableCredential","AlumniCredential"],"validFrom":"2023-01-01T00:00:00Z"}"#
        );
        let hex: String = Sha256::digest(canon.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "59b7cb6251b8991add1ce0bc83107e3db9dbbab5bd2c28f687db1a03abc92f19");
    }

    #[test]
    fn w3c_de_handtekening_is_byte_voor_byte_die_uit_voorbeeld_38_en_klopt() {
        let vm = format!("{W3C_DID}#{}", &W3C_DID["did:key:".len()..]);
        let s = sign_eddsa_jcs_2022(
            &w3c_doc(),
            &seed(),
            opts(&[("created", "2023-02-24T23:36:38Z"), ("verificationMethod", &vm), ("proofPurpose", "assertionMethod")]),
        );
        assert_eq!(
            s["proof"]["proofValue"],
            "z2HnFSSPPBzR36zdDgK8PbEHeXbR56YF24jwMpt3R1eHXQzJDMWS93FCzpvJpwTWd3GAVFuUfjoJdcnTMuVor51aX"
        );
        assert!(verify_eddsa_jcs_2022(&s, &public_key_from_did_key(W3C_DID).unwrap()));
    }

    #[test]
    fn base58_overleeft_voorloopnullen_en_een_retour() {
        for bytes in [vec![], vec![0], vec![0, 0, 0xff], vec![0xde, 0xad, 0xbe, 0xef], vec![0, 0, 0, 0, 0, 1]] {
            assert_eq!(base58_decode(&base58_encode(&bytes)).unwrap(), bytes);
        }
        assert_eq!(base58_decode("0OIl"), None, "tekens buiten het alfabet");
    }

    #[test]
    fn alleen_een_ed25519_did_key_wordt_als_sleutel_gelezen() {
        assert!(public_key_from_did_key(W3C_DID).is_some());
        assert_eq!(public_key_from_did_key("did:key:zDnaerDaTF5BXEavCrfRZEk316dpbLsfPDZ3WJ5hRTPFU2169"), None, "P-256");
        assert_eq!(public_key_from_did_key("did:web:example.com"), None);
        assert_eq!(public_key_from_did_key(&format!("{W3C_DID}#frag")), None);
    }

    const ACTOR: &str = "https://test.example/ap/users/kind";

    fn verklaring(extra: &[(&str, Value)], actor: &str, vm: &str) -> Value {
        let mut doc = json!({
            "@context": STATEMENT_CONTEXT,
            "type": "VerifiableIdentityStatement",
            "subject": W3C_DID,
            "alsoKnownAs": actor,
        })
        .as_object()
        .unwrap()
        .clone();
        for (k, v) in extra {
            doc.insert(k.to_string(), v.clone());
        }
        sign_eddsa_jcs_2022(
            &doc,
            &seed(),
            opts(&[("created", "2026-10-24T10:00:00Z"), ("verificationMethod", vm), ("proofPurpose", "assertionMethod")]),
        )
    }

    #[test]
    fn een_goede_verklaring_wordt_aangenomen() {
        assert_eq!(check_statement(&verklaring(&[], ACTOR, W3C_DID), ACTOR), Ok(W3C_DID.to_owned()));
    }

    #[test]
    fn elke_regel_van_c390_weigert_met_zijn_eigen_reden() {
        assert_eq!(
            check_statement(&verklaring(&[], "https://elders.example/users/x", W3C_DID), ACTOR),
            Err("alsoKnownAs_is_not_this_actor")
        );
        let vm = format!("{W3C_DID}#{}", &W3C_DID[8..]);
        assert_eq!(check_statement(&verklaring(&[], ACTOR, &vm), ACTOR), Err("verificationMethod_is_not_subject"));

        let mut anders = verklaring(&[], ACTOR, W3C_DID);
        anders["type"] = "Note".into();
        assert_eq!(check_statement(&anders, ACTOR), Err("wrong_type"));

        let mut geknoeid = verklaring(&[], ACTOR, W3C_DID);
        geknoeid["proof"]["created"] = "2030-01-01T00:00:00Z".into();
        assert_eq!(check_statement(&geknoeid, ACTOR), Err("bad_signature"), "een gewijzigd veld in de proof");

        let mut ander = verklaring(&[], ACTOR, W3C_DID);
        ander["extra"] = "erbij".into();
        assert_eq!(check_statement(&ander, ACTOR), Err("bad_signature"), "een veld erbij in het document");

        let mut zonder = verklaring(&[], ACTOR, W3C_DID);
        zonder.as_object_mut().unwrap().shift_remove("proof");
        assert_eq!(check_statement(&zonder, ACTOR), Err("no_proof"));

        let groot = verklaring(&[("ballast", Value::from("x".repeat(5000)))], ACTOR, W3C_DID);
        assert_eq!(check_statement(&groot, ACTOR), Err("too_large"));

        assert_eq!(check_statement(&json!([1]), ACTOR), Err("not_an_object"));
    }

    #[test]
    fn een_proof_context_die_niet_in_het_document_staat_klopt_niet() {
        let mut v = verklaring(&[], ACTOR, W3C_DID);
        v.as_object_mut().unwrap().shift_remove("@context");
        assert!(!verify_eddsa_jcs_2022(&v, &public_key_from_did_key(W3C_DID).unwrap()));
    }

    #[test]
    fn read_proofs_leest_alleen_een_array() {
        assert_eq!(read_proofs(None), Vec::<Value>::new());
        assert_eq!(read_proofs(Some("")), Vec::<Value>::new());
        assert_eq!(read_proofs(Some("{\"a\":1}")), Vec::<Value>::new());
        assert_eq!(read_proofs(Some("kapot")), Vec::<Value>::new());
        assert_eq!(read_proofs(Some("[1,{\"a\":2}]")).len(), 2);
    }
}
