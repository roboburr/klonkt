//! De HTTP-laag die in Node uit Express en zijn middleware kwam.

pub mod body;
pub mod mime_types;
pub mod negotiate;
pub mod rate_limit;
pub mod reply;
pub mod request;
pub(crate) use klonkt_foundation::js;
pub(crate) use klonkt_config::config;

use axum::extract::Request;

/// Het pad zoals Express het zou matchen, vóór de router het ziet.
///
/// - Voorloopslashes samenvoegen: een Apache-proxy met `RewriteRule ^(.*)$
///   http://localhost:3000/$1` stuurt `//pad`, en dan matchte niets (server.js).
/// - Eén slash aan het eind weglaten: Express' routes zijn niet strikt, `/x/`
///   matcht `/x`. axum is wel strikt.
pub fn normalize_path(mut req: Request) -> Request {
    // `req.originalUrl`: zoals het verzoek binnenkwam. axum zet dit zelf
    // alleen als het er nog niet is, dus het blijft het ongenormaliseerde.
    let original = axum::extract::OriginalUri(req.uri().clone());
    req.extensions_mut().insert(original);
    let path = req.uri().path();
    let mut new_path = if path.starts_with("//") {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        path.to_owned()
    };
    if new_path.len() > 1 && new_path.ends_with('/') {
        new_path.pop();
    }
    // Express kijkt niet naar hoofdletters, axum wel. Voor de upload van een
    // video uit de webeditor (shaer-3y5a.1) het vaste deel zoals de route het
    // schrijft; het id blijft zoals het kwam.
    const VIDEO_UPLOAD: &str = "/posts/video-upload";
    if new_path.len() >= VIDEO_UPLOAD.len()
        && new_path.is_char_boundary(VIDEO_UPLOAD.len())
        && new_path[..VIDEO_UPLOAD.len()].eq_ignore_ascii_case(VIDEO_UPLOAD)
        && matches!(new_path.as_bytes().get(VIDEO_UPLOAD.len()), None | Some(b'/'))
    {
        new_path.replace_range(..VIDEO_UPLOAD.len(), VIDEO_UPLOAD);
    }
    if new_path != path {
        let pq = match req.uri().query() {
            Some(q) => format!("{new_path}?{q}"),
            None => new_path,
        };
        let mut parts = req.uri().clone().into_parts();
        if let Ok(pq) = pq.parse() {
            parts.path_and_query = Some(pq);
            if let Ok(uri) = axum::http::Uri::from_parts(parts) {
                *req.uri_mut() = uri;
            }
        }
    }
    req
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    fn path_of(uri: &str) -> String {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        normalize_path(req).uri().to_string()
    }

    #[test]
    fn paden_als_express_ze_matcht() {
        assert_eq!(path_of("//.well-known/nodeinfo"), "/.well-known/nodeinfo");
        assert_eq!(path_of("///nodeinfo/2.1?x=1"), "/nodeinfo/2.1?x=1");
        assert_eq!(path_of("/nodeinfo/2.1/"), "/nodeinfo/2.1");
        assert_eq!(path_of("/"), "/");
        assert_eq!(path_of("/a?b=/"), "/a?b=/");
        assert_eq!(path_of("/Posts/Video-Upload/AbC/?x=1"), "/posts/video-upload/AbC?x=1");
        assert_eq!(path_of("/POSTS/VIDEO-UPLOAD"), "/posts/video-upload");
        assert_eq!(path_of("/posts/video-uploads"), "/posts/video-uploads");
    }
}

/// Een queryparameter zoals Express (qs) hem aan de route gaf en de route hem met
/// `String(...)` las: herhaald (`?a=1&a=2`) wordt het `1,2`.
pub fn query_param(raw: Option<&str>, name: &str) -> Option<String> {
    let raw = raw?;
    let array = format!("{name}[]");
    let values: Vec<String> = url::form_urlencoded::parse(raw.as_bytes())
        .filter(|(k, _)| k == name || *k == array)
        .map(|(_, v)| v.into_owned())
        .collect();
    (!values.is_empty()).then(|| values.join(","))
}
