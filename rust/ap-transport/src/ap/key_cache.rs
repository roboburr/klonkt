//! De sleutelcache (`ap-key-cache.js`, shaer-94pb punt 6): actor-URL -> het
//! opgehaalde actor-document waarmee een HTTP-signature gecontroleerd wordt.
//!
//! Per FederationState in plaats van procesbreed, zodat toetsen elkaar nooit zien.
//! Bewaart met een TTL van 12 uur, maximaal 2000 actoren (LRU) en hooguit
//! 64 KiB per document; herhaald ophalen bij een niet-kloppende handtekening
//! mag per actor hooguit eens per minuut.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

const TTL: Duration = Duration::from_secs(12 * 60 * 60);
const OPNIEUW: Duration = Duration::from_secs(60);
const MAX: usize = 2000;
const MAX_BYTES: usize = 64 * 1024;

#[derive(Debug)]
struct Entry {
    actor_url: String,
    doc: Value,
    expires_at: Instant,
    refetched_at: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct ActorKeyCache {
    inner: Mutex<VecDeque<Entry>>,
}

impl ActorKeyCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// `getCachedActorKey(actorUrl, nu)`
    pub fn get(&self, actor_url: &str) -> Option<Value> {
        self.get_at(actor_url, Instant::now())
    }

    fn get_at(&self, actor_url: &str, now: Instant) -> Option<Value> {
        let mut q = self.inner.lock().expect("key_cache lock");
        let pos = q.iter().position(|e| e.actor_url == actor_url)?;
        if q[pos].expires_at <= now {
            q.remove(pos);
            return None;
        }
        let mut entry = q.remove(pos)?;
        let doc = entry.doc.clone();
        // LRU: achteraan invoegen als jongste.
        q.push_back(std::mem::replace(&mut entry, Entry {
            actor_url: String::new(),
            doc: Value::Null,
            expires_at: now,
            refetched_at: None,
        }));
        Some(doc)
    }

    /// `rememberActorKey(actorUrl, doc, nu)`
    pub fn remember(&self, actor_url: &str, doc: &Value) {
        self.remember_at(actor_url, doc, Instant::now());
    }

    fn remember_at(&self, actor_url: &str, doc: &Value, now: Instant) {
        if actor_url.is_empty() {
            return;
        }
        let has_pem = doc
            .get("publicKey")
            .and_then(|k| k.get("publicKeyPem"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if !has_pem {
            return;
        }
        if crate::js::stringify(doc).len() > MAX_BYTES {
            return;
        }
        let mut q = self.inner.lock().expect("key_cache lock");
        let prev_refetched = q
            .iter()
            .position(|e| e.actor_url == actor_url)
            .and_then(|i| q.remove(i))
            .and_then(|e| e.refetched_at);
        q.push_back(Entry {
            actor_url: actor_url.to_owned(),
            doc: doc.clone(),
            expires_at: now + TTL,
            refetched_at: prev_refetched,
        });
        while q.len() > MAX {
            q.pop_front();
        }
    }

    /// `mayRefetchActorKey(actorUrl, nu)`: eens per minuut per actor; het
    /// antwoord telt meteen als poging.
    pub fn may_refetch(&self, actor_url: &str) -> bool {
        self.may_refetch_at(actor_url, Instant::now())
    }

    fn may_refetch_at(&self, actor_url: &str, now: Instant) -> bool {
        let mut q = self.inner.lock().expect("key_cache lock");
        let Some(entry) = q.iter_mut().find(|e| e.actor_url == actor_url) else {
            return true;
        };
        if entry.refetched_at.is_some_and(|t| now.saturating_duration_since(t) < OPNIEUW) {
            return false;
        }
        entry.refetched_at = Some(now);
        true
    }

    /// `forgetActorKey(actorUrl)`
    pub fn forget(&self, actor_url: &str) {
        if actor_url.is_empty() {
            return;
        }
        let mut q = self.inner.lock().expect("key_cache lock");
        if let Some(pos) = q.iter().position(|e| e.actor_url == actor_url) {
            q.remove(pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(id: &str) -> Value {
        json!({ "id": id, "publicKey": { "id": format!("{id}#main-key"), "publicKeyPem": "PEM" } })
    }

    #[test]
    fn ttl_refetch_en_groottegrens() {
        let cache = ActorKeyCache::new();
        let t0 = Instant::now();
        cache.remember_at("https://a.example/u/1", &sample("https://a.example/u/1"), t0);
        assert!(cache.get_at("https://a.example/u/1", t0 + Duration::from_secs(60)).is_some());
        assert!(cache.may_refetch_at("https://a.example/u/1", t0 + Duration::from_secs(10)));
        assert!(!cache.may_refetch_at("https://a.example/u/1", t0 + Duration::from_secs(30)));
        assert!(cache.may_refetch_at("https://a.example/u/1", t0 + Duration::from_secs(70)));
        assert!(cache.get_at("https://a.example/u/1", t0 + TTL).is_none());

        // Te groot document gaat er niet in.
        let huge = json!({ "id": "x", "bio": "x".repeat(MAX_BYTES), "publicKey": { "publicKeyPem": "PEM" } });
        cache.remember_at("https://a.example/huge", &huge, t0);
        assert!(cache.get_at("https://a.example/huge", t0).is_none());
    }
}
