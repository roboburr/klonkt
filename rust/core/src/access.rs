//! Wie mag een post lezen (services/PostAccessService.js), en wie kijkt er
//! (`viewerFor` uit OpenWebAuthService.js).
//!
//! Het besluit staat hier en nergens anders: de tijdlijn, de leesstroom en de
//! postpagina vragen het allemaal aan `post_access`. De templates kiezen alleen
//! de vorm.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::ap::is_truthy;
use crate::js;
use crate::render::{PageRequest, can_admin_site};

/// `viewerFor(req, site, extra)`: alles wat een poort over de bezoeker moet
/// weten.
#[derive(Clone, Debug, Default)]
pub struct Viewer {
    pub user: Option<Value>,
    pub site: Option<Value>,
    pub fedi_actor: Option<String>,
    pub is_follower: bool,
    /// De betaalde post die deze bezoeker in deze sessie ontgrendelde.
    pub unlocked_slug: Option<Value>,
}

/// `isFollowerOf(slug, actorUri)`: volgt deze actor deze site?
pub fn is_follower_of(conn: &Connection, slug: &Value, actor: &str) -> rusqlite::Result<bool> {
    if !is_truthy(slug) || actor.is_empty() {
        return Ok(false);
    }
    conn.query_row("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ? LIMIT 1", [js::to_js_string(slug), actor.to_owned()], |_| {
        Ok(())
    })
    .optional()
    .map(|r| r.is_some())
}

/// `viewerFor(req, site, { unlockedSlug })`.
pub fn viewer_for(conn: &Connection, req: &PageRequest, site: Option<&Value>, unlocked_slug: Option<Value>) -> rusqlite::Result<Viewer> {
    let fedi_actor = req.owa_actor.clone();
    let is_follower = match (&fedi_actor, site) {
        (Some(a), Some(s)) => is_follower_of(conn, s.get("slug").unwrap_or(&Value::Null), a)?,
        _ => false,
    };
    Ok(Viewer {
        user: req.user.clone().filter(is_truthy),
        site: site.cloned(),
        fedi_actor,
        is_follower,
        unlocked_slug,
    })
}

/// Wat een bezoeker van een post mag zien.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Full,
    Paid,
    Fan,
    Forbidden,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Access::Full => "full",
            Access::Paid => "paid",
            Access::Fan => "fan",
            Access::Forbidden => "forbidden",
        }
    }
}

/// `PermissionsService.canEditPost(user, post, site)`.
pub fn can_edit_post(conn: &Connection, user: Option<&Value>, post: &Value, site: Option<&Value>) -> rusqlite::Result<bool> {
    let Some(user) = user.filter(|u| is_truthy(u)) else { return Ok(false) };
    if user.get("role").and_then(Value::as_str) == Some("god") {
        return Ok(true);
    }
    // `user.id === post.author_id`: zelfde soort en zelfde waarde (en twee
    // keer undefined is ook gelijk).
    if user.get("id") == post.get("author_id") {
        return Ok(true);
    }
    can_admin_site(conn, Some(user), site)
}

/// `seesFriendsOnly({ user, isFollower })`: een vriendenpost is voor wie
/// ingelogd is of de site volgt.
pub fn sees_friends_only(v: &Viewer) -> bool {
    v.user.is_some() || v.is_follower
}

/// `postAccess(post, viewer)`.
pub fn post_access(conn: &Connection, post: &Value, v: &Viewer) -> rusqlite::Result<Access> {
    if !is_truthy(post) {
        return Ok(Access::Forbidden);
    }
    let can_edit = v.user.is_some() && can_edit_post(conn, v.user.as_ref(), post, v.site.as_ref())?;
    if post.get("status").and_then(Value::as_str) != Some("published") && !can_edit {
        return Ok(Access::Forbidden);
    }
    if can_edit {
        return Ok(Access::Full);
    }
    if post.get("ap_visibility").and_then(Value::as_str) == Some("direct") {
        return Ok(Access::Forbidden);
    }
    let field = |k: &str| post.get(k).unwrap_or(&Value::Null);
    if is_truthy(field("paid")) {
        let unlocked = v.unlocked_slug.as_ref().filter(|u| is_truthy(u)).map(js::to_js_string).unwrap_or_default();
        // `String(post.slug)`: een ontbrekende slug is "undefined".
        let slug = post.get("slug").map_or_else(|| "undefined".to_owned(), js::to_js_string);
        if unlocked != slug {
            return Ok(Access::Paid);
        }
    }
    if is_truthy(field("fan_only")) && !sees_friends_only(v) {
        return Ok(Access::Fan);
    }
    Ok(Access::Full)
}

/// `openbaarSql(a)`: alleen wat iedereen mag lezen. Voor de lijsten die uit
/// de inhoud putten (zoeken, de tagpagina): daar is meedoen al prijsgeven.
pub fn openbaar_sql(a: &str) -> String {
    format!("({a}fan_only IS NULL OR {a}fan_only = 0) AND COALESCE({a}ap_visibility, '') NOT IN ('friends', 'direct')")
}

/// `nietDirectSql(a)`: geen post voor alleen de mensen erin.
pub fn niet_direct_sql(a: &str) -> String {
    format!("COALESCE({a}ap_visibility, '') <> 'direct'")
}

/// `listingRow(post, viewer)`: een vriendenpost staat in de lijst, maar wie
/// hem niet mag lezen krijgt hem zonder inhoud.
pub fn listing_row(conn: &Connection, post: Value, v: &Viewer) -> rusqlite::Result<Value> {
    let access = if is_truthy(&post) { Some(post_access(conn, &post, v)?) } else { None };
    // De eigen video van een betaalde post staat achter de muur, dus een tegel
    // kan hem niet laten zien: dan liever de titel dan een leeg kader.
    if access == Some(Access::Paid) {
        let mut post = post;
        if let Value::Object(m) = &mut post {
            let content = m.get("content").filter(|c| is_truthy(c)).map(crate::js::to_js_string).unwrap_or_default();
            m.insert("content".into(), json!(crate::video_store::strip_video_tags(&content)));
        }
        return Ok(post);
    }
    if access != Some(Access::Fan) {
        return Ok(post);
    }
    let mut post = post;
    if let Value::Object(m) = &mut post {
        m.insert("content".into(), json!(""));
        m.insert("content_rendered".into(), json!(""));
        m.insert("tags".into(), Value::Null);
        m.insert("locked".into(), json!(true));
    }
    Ok(post)
}

/// `postEntry(post, viewer, { renderBody })`: wat de leesstroom van één post
/// toont. Het lijf wordt alleen gemaakt als de bezoeker het mag lezen.
pub fn post_entry(
    conn: &Connection,
    post: &Value,
    v: &Viewer,
    render_body: impl FnOnce(&Value) -> rusqlite::Result<String>,
) -> rusqlite::Result<Value> {
    let access = post_access(conn, post, v)?;
    let full = access == Access::Full;
    let teaser = match access {
        Access::Full | Access::Forbidden => Value::Null,
        Access::Fan => {
            let excerpt = post.get("excerpt").filter(|e| is_truthy(e)).map(js::to_js_string).unwrap_or_default();
            let t = js::trim(&excerpt);
            if t.is_empty() { Value::Null } else { json!(t) }
        }
        Access::Paid => json!(crate::post_body::paid_teaser(post, 280)),
    };
    let content_html = if full { json!(render_body(post)?) } else { Value::Null };
    Ok(json!({
        "slug": post.get("slug").cloned().unwrap_or(Value::Null),
        "title": post.get("title").filter(|t| is_truthy(t)).cloned().unwrap_or(json!("")),
        "access": access.as_str(),
        "teaser": teaser,
        "content_html": content_html,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../../tests/fixtures/schema.sql")).unwrap();
        c
    }

    fn post(extra: Value) -> Value {
        let mut p = json!({ "slug": "een", "status": "published", "author_id": "u1", "paid": 0, "fan_only": 0 });
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    }

    #[test]
    fn de_poorten() {
        let c = conn();
        let gast = Viewer::default();
        assert_eq!(post_access(&c, &post(json!({})), &gast).unwrap(), Access::Full);
        assert_eq!(post_access(&c, &post(json!({ "status": "draft" })), &gast).unwrap(), Access::Forbidden);
        assert_eq!(post_access(&c, &post(json!({ "ap_visibility": "direct" })), &gast).unwrap(), Access::Forbidden);
        assert_eq!(post_access(&c, &post(json!({ "paid": 1 })), &gast).unwrap(), Access::Paid);
        let open = Viewer { unlocked_slug: Some(json!("een")), ..Viewer::default() };
        assert_eq!(post_access(&c, &post(json!({ "paid": 1 })), &open).unwrap(), Access::Full);
        assert_eq!(post_access(&c, &post(json!({ "fan_only": 1 })), &gast).unwrap(), Access::Fan);
        let volger = Viewer { is_follower: true, ..Viewer::default() };
        assert_eq!(post_access(&c, &post(json!({ "fan_only": 1 })), &volger).unwrap(), Access::Full);
        let auteur = Viewer { user: Some(json!({ "id": "u1", "role": "member" })), ..Viewer::default() };
        assert_eq!(post_access(&c, &post(json!({ "status": "draft", "ap_visibility": "direct" })), &auteur).unwrap(), Access::Full);
        let ander = Viewer { user: Some(json!({ "id": "u2", "role": "member" })), ..Viewer::default() };
        assert_eq!(post_access(&c, &post(json!({ "status": "draft" })), &ander).unwrap(), Access::Forbidden);
        assert_eq!(post_access(&c, &post(json!({ "fan_only": 1 })), &ander).unwrap(), Access::Full);
    }

    #[test]
    fn een_vriendenpost_in_de_lijst() {
        let c = conn();
        let rij = listing_row(&c, post(json!({ "fan_only": 1, "content": "<p>x</p>", "tags": "a" })), &Viewer::default()).unwrap();
        assert_eq!((rij["content"].clone(), rij["tags"].clone(), rij["locked"].clone()), (json!(""), Value::Null, json!(true)));
        let e = post_entry(&c, &post(json!({ "fan_only": 1, "excerpt": "  hoi " })), &Viewer::default(), |_| Ok("nee".into())).unwrap();
        assert_eq!(e, json!({ "slug": "een", "title": "", "access": "fan", "teaser": "hoi", "content_html": null }));
    }
}
