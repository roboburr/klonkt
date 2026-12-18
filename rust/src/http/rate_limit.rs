//! Rate limiting zoals express-rate-limit 7 het deed (middleware/rate-limit.js):
//! een teller per sleutel in het geheugen, met een eigen venster per sleutel dat
//! begint bij zijn eerste verzoek. Eén proces, dus geen gedeelde opslag nodig.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderName, HeaderValue};

struct Client {
    hits: u64,
    reset_at: Instant,
}

/// Wat één verzoek van de limiet weet: genoeg voor de headers en de 429.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub limit: u64,
    pub remaining: u64,
    /// Seconden tot het venster van deze sleutel opnieuw begint, naar boven afgerond.
    pub reset_secs: u64,
    pub window_secs: u64,
    pub limited: bool,
}

pub struct RateLimiter {
    limit: u64,
    window: Duration,
    /// `skipSuccessfulRequests`.
    skip_successful: bool,
    state: Mutex<(HashMap<String, Client>, Instant)>,
}

impl RateLimiter {
    pub fn new(limit: u64, window: Duration) -> Self {
        RateLimiter { limit, window, skip_successful: false, state: Mutex::new((HashMap::new(), Instant::now())) }
    }

    /// `apReadLimiter`: 300 per minuut per IP (of per IPv6-/64), ruim genoeg voor
    /// een fediverse-server, krap genoeg voor iemand die alles leeg wil trekken.
    pub fn ap_read() -> Self {
        Self::new(300, Duration::from_secs(60))
    }

    /// `apInboxLimiter`: 120 POSTs per minuut per IP voor inkomende inboxen.
    pub fn ap_inbox() -> Self {
        Self::new(120, Duration::from_secs(60))
    }

    /// `loginLimiter`: vijf mislukte pogingen per kwartier per IP.
    pub fn login() -> Self {
        RateLimiter { skip_successful: true, ..Self::new(5, Duration::from_secs(15 * 60)) }
    }

    /// `registerLimiter`: vijf pogingen per uur per IP, gelukt of niet, samen
    /// voor het eerste account, aanmelden in PAP en de resetlink.
    pub fn register() -> Self {
        Self::new(5, Duration::from_secs(60 * 60))
    }

    /// `resetLimiter`: tien pogingen per kwartier per IP op `/auth/reset/:token` (`shaer-brtc`).
    pub fn reset() -> Self {
        Self::new(10, Duration::from_secs(15 * 60))
    }

    /// `owaMagicLimiter`: twintig pogingen per uur per site-slug op `POST /magic`.
    pub fn owa_magic() -> Self {
        Self::new(20, Duration::from_secs(60 * 60))
    }

    /// `accountDeletionLimiter`: vijf mislukte pogingen per kwartier per IP op `POST /account/delete`.
    pub fn account_deletion() -> Self {
        RateLimiter { skip_successful: true, ..Self::new(5, Duration::from_secs(15 * 60)) }
    }

    /// Telt een gelukt verzoek achteraf niet mee (`skipSuccessfulRequests`)?
    pub fn skips_successful(&self) -> bool {
        self.skip_successful
    }

    /// `store.decrement(key)`: met `skipSuccessfulRequests` telt een verzoek
    /// dat lukte (status onder 400) achteraf niet mee.
    pub fn decrement(&self, key: &str) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = guard.0.get_mut(key) {
            c.hits = c.hits.saturating_sub(1);
        }
    }

    pub fn hit(&self, key: &str) -> Hit {
        self.hit_at(key, Instant::now())
    }

    /// [`RateLimiter::hit`] op een gegeven tijdstip, voor de toetsen.
    pub fn hit_at(&self, key: &str, now: Instant) -> Hit {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (clients, last_sweep) = &mut *guard;
        // Opruimen eens per venster, zoals de MemoryStore dat met een interval doet.
        if now.saturating_duration_since(*last_sweep) >= self.window {
            clients.retain(|_, c| c.reset_at > now);
            *last_sweep = now;
        }
        let client = clients
            .entry(key.to_owned())
            .or_insert_with(|| Client { hits: 0, reset_at: now + self.window });
        if client.reset_at <= now {
            client.hits = 0;
            client.reset_at = now + self.window;
        }
        client.hits += 1;
        let ms = client.reset_at.saturating_duration_since(now).as_millis() as u64;
        Hit {
            limit: self.limit,
            remaining: self.limit.saturating_sub(client.hits),
            reset_secs: ms.div_ceil(1000),
            window_secs: self.window.as_millis().div_ceil(1000) as u64,
            limited: client.hits > self.limit,
        }
    }
}

impl Hit {
    /// `standardHeaders: true` is draft-6: RateLimit-Policy, -Limit, -Remaining,
    /// -Reset. Bij een weigering ook Retry-After.
    pub fn apply(&self, headers: &mut HeaderMap) {
        let mut set = |name: &'static str, v: String| {
            headers.insert(HeaderName::from_static(name), HeaderValue::from_str(&v).expect("getal"));
        };
        set("ratelimit-policy", format!("{};w={}", self.limit, self.window_secs));
        set("ratelimit-limit", self.limit.to_string());
        set("ratelimit-remaining", self.remaining.to_string());
        set("ratelimit-reset", self.reset_secs.to_string());
        if self.limited {
            set("retry-after", self.reset_secs.to_string());
        }
    }
}

/// De tekst van express-rate-limit bij een 429.
pub const TOO_MANY: &str = "Too many requests, please try again later.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_301e_binnen_een_minuut_wordt_geweigerd() {
        let rl = RateLimiter::ap_read();
        let t0 = Instant::now();
        let first = rl.hit_at("a", t0);
        assert_eq!((first.remaining, first.reset_secs, first.limited), (299, 60, false));
        for _ in 1..300 {
            assert!(!rl.hit_at("a", t0).limited);
        }
        let over = rl.hit_at("a", t0 + Duration::from_millis(30_500));
        assert!(over.limited);
        assert_eq!((over.remaining, over.reset_secs), (0, 30));
        assert!(!rl.hit_at("b", t0).limited, "een andere sleutel heeft een eigen teller");
    }

    #[test]
    fn het_venster_begint_opnieuw_na_een_minuut() {
        let rl = RateLimiter::new(2, Duration::from_secs(60));
        let t0 = Instant::now();
        rl.hit_at("a", t0);
        rl.hit_at("a", t0);
        assert!(rl.hit_at("a", t0).limited);
        let later = rl.hit_at("a", t0 + Duration::from_secs(60));
        assert_eq!((later.limited, later.remaining, later.reset_secs), (false, 1, 60));
    }
}
