//! Wachtwoorden zoals bcryptjs ze maakte en controleerde.
//!
//! bcryptjs 2.4 schrijft `$2a$`; de bcrypt-crate standaard `$2b$`. Het
//! algoritme is voor UTF-8 hetzelfde, maar een hash die Rust opslaat heeft
//! dezelfde vorm als een van Node, zodat de tabel `users` er niet aan te zien
//! is welke server hem schreef.

use std::sync::LazyLock;

use serde_json::Value;

use crate::js;

/// De kost die Node overal gebruikte (`bcrypt.hashSync(x, 10)`).
pub const COST: u32 = 10;

/// `DUMMY_HASH` uit routes/auth.js: altijd één bcrypt-vergelijking bij het
/// inloggen, ook voor een gebruiker die niet bestaat, zodat de responstijd
/// niets verraadt.
pub static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| bcrypt::hash("constant-time-login-guard", COST).expect("bcrypt met een geldige kost"));

/// `bcrypt.hashSync(password, 10)`. Wat geen tekst is, liet bcryptjs gooien.
pub fn hash_sync(password: &Value) -> Result<String, String> {
    let Value::String(p) = password else {
        return Err(format!("Error: Illegal arguments: {}, string", js::type_of(password)));
    };
    bcrypt::hash_with_result(p, COST)
        .map(|h| h.format_for_version(bcrypt::Version::TwoA))
        .map_err(|e| format!("Error: {e}"))
}

/// `bcrypt.compareSync(password, hash)`: een hash van de verkeerde lengte is
/// gewoon fout; een onleesbare gooide.
pub fn compare(password: &str, hash: &str) -> Result<bool, String> {
    if js::utf16_len(hash) != 60 {
        return Ok(false);
    }
    bcrypt::verify(password, hash).map_err(|_| format!("Error: Invalid salt version: {}", hash.get(..2).unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bcryptjs_hashes_kloppen() {
        // Uit Node: require('bcryptjs').hashSync('geheim', 4).
        let hash = "$2a$04$EDVVAL4p4RbhuNEPz66kJ.YkZzJgC.VtvoX/4R4qm6yMpA5.3mP.6";
        assert_eq!(compare("geheim", hash), Ok(true));
        assert_eq!(compare("anders", hash), Ok(false));
        assert_eq!(compare("geheim", "x"), Ok(false), "een hash van de verkeerde lengte is gewoon fout");
    }

    #[test]
    fn een_nieuwe_hash_heeft_de_vorm_van_bcryptjs() {
        let h = hash_sync(&json!("nieuwgeheim")).unwrap();
        assert!(h.starts_with("$2a$10$"), "{h}");
        assert_eq!(compare("nieuwgeheim", &h), Ok(true));
        assert_eq!(hash_sync(&json!(12345678)), Err("Error: Illegal arguments: number, string".into()));
        assert_eq!(hash_sync(&json!(["x"])), Err("Error: Illegal arguments: object, string".into()));
    }
}
