//! Toeval zoals Node het uit `crypto` haalde: voor tokens en id's.

/// `crypto.randomBytes(n)`.
pub fn bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("het besturingssysteem geeft toeval");
    b
}

/// `crypto.randomBytes(n).toString('hex')`.
pub fn hex<const N: usize>() -> String {
    bytes::<N>().iter().map(|b| format!("{b:02x}")).collect()
}

/// `crypto.randomUUID()`, en `uuid.v4()`: versie 4, kleine letters, met
/// streepjes.
pub fn uuid_v4() -> String {
    let mut b = bytes::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_uuid_heeft_de_vorm_van_versie_4() {
        let id = uuid_v4();
        let re = regex::Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$").unwrap();
        assert!(re.is_match(&id), "{id}");
        assert_ne!(uuid_v4(), id);
        assert_eq!(hex::<32>().len(), 64);
    }
}
