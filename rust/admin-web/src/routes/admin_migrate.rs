//! Beheer Migreren (`src/routes/admin-migrate.js`): `/admin/migrate/*`.

use std::sync::LazyLock;

use axum::extract::{Extension, FromRequest, Multipart, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::Response;
use regex::Regex;
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access};
use super::admin_sites::parse_ap_aliases;
use super::{query_param, read_body, respond};
use crate::ap::actor::derive_handle;
use crate::ap::actor_id;
use crate::ap::migration::{ingest_from_source, migration_status};
use crate::app::AppState;
use crate::archive_export::{build_archive, zip_bytes};
use crate::archive_import::{import_archive, read_archive_zip};
use crate::http::reply::Reply;
use crate::render::render_page;
use crate::session::Session;
use crate::{js, page_data};

const MAX_UPLOAD: usize = 512 * 1024 * 1024;
const MAX_EXPORT: u64 = 512 * 1024 * 1024;

static HANDLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^@[^@\s]+@[^@\s]+$").unwrap());

fn mb(bytes: u64) -> String {
    let n = bytes as f64;
    if n < 1024.0 * 1024.0 {
        format!("{} kB", ((n / 1024.0).round() as i64).max(1))
    } else {
        format!("{} MB", crate::view::js_to_fixed(n / (1024.0 * 1024.0), 1))
    }
}

fn tellen(conn: &Connection, cfg: &crate::config::Config, site: Option<&Value>) -> (Option<Value>, Option<String>) {
    let Some(slug) = site.and_then(|s| s.get("slug")).and_then(Value::as_str) else {
        return (None, None);
    };
    let files = match build_archive(conn, cfg, slug, false) {
        Ok(f) => f,
        Err(e) => return (None, Some(e)),
    };
    let bytes: u64 = files.values().map(|e| e.len()).sum();
    let manifest: Value = files
        .get("manifest.json")
        .and_then(|e| match e {
            crate::archive_export::ExportEntry::Bytes(b) => serde_json::from_slice(b).ok(),
            _ => None,
        })
        .unwrap_or(Value::Null);
    let mut counts: Map<String, Value> = manifest.get("counts").and_then(Value::as_object).cloned().unwrap_or_default();
    let media_weg = counts.get("mediaMissing").and_then(Value::as_u64).unwrap_or(0);
    let audio_missing = counts.get("audioMissing").and_then(Value::as_u64).unwrap_or(0);
    counts.insert("bytes".into(), json!(bytes));
    counts.insert("groot".into(), json!(bytes > MAX_EXPORT));
    counts.insert("ontbrekend".into(), json!(media_weg));
    counts.insert("audioMissing".into(), json!(audio_missing));
    (Some(Value::Object(counts)), None)
}

fn alias_tekst(site: Option<&Value>) -> String {
    let raw = site.and_then(|s| s.get("ap_aliases")).and_then(Value::as_str).unwrap_or("[]");
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(raw) else {
        return String::new();
    };
    list.into_iter()
        .map(|v| {
            let u = js::to_js_string(&v);
            let h = derive_handle(&u);
            if HANDLE_RE.is_match(&h) { h } else { u }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn bron_kandidaat(site: Option<&Value>) -> Option<String> {
    let raw = site.and_then(|s| s.get("ap_aliases")).and_then(Value::as_str).unwrap_or("[]");
    let Value::Array(list) = serde_json::from_str::<Value>(raw).ok()? else {
        return None;
    };
    list.into_iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .find(|u| {
            let l = u.to_ascii_lowercase();
            l.starts_with("http://") || l.starts_with("https://")
        })
}

fn stappen(site: Option<&Value>, mig: Option<&Value>) -> Value {
    let alias = alias_tekst(site).trim().to_owned();
    let moved_to = site.and_then(|s| s.get("moved_to")).is_some_and(crate::ap::is_truthy);
    let moves = mig.and_then(|m| m.get("moves")).and_then(Value::as_i64).unwrap_or(0);
    let total = mig.and_then(|m| m.get("total")).and_then(Value::as_i64).unwrap_or(0);
    json!({
        "isOud": moved_to,
        "geclaimd": !alias.is_empty(),
        "aangekondigd": moved_to || moves > 0,
        "opgehaald": total > 0,
    })
}

fn load_site_full(conn: &Connection, site_id: &str) -> rusqlite::Result<Option<Value>> {
    use rusqlite::OptionalExtension;
    conn.query_row("SELECT * FROM sites WHERE id = ?", [site_id], crate::render::row_object)
        .optional()
        .map(|o| o.map(Value::Object))
}

/// `GET /admin/migrate`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let q_success = query_param(q, "success").filter(|s| !s.is_empty());
    let q_error = query_param(q, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let site = match site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) {
                Some(id) => load_site_full(conn, id)?,
                None => None,
            };
            let (telling, fout) = tellen(conn, &st.cfg, site.as_ref());
            let mig = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).map(|sl| migration_status(conn, sl));
            let stap = stappen(site.as_ref(), mig.as_ref());
            let moved_to = site.as_ref().and_then(|s| s.get("moved_to")).filter(|v| crate::ap::is_truthy(v)).cloned().unwrap_or(Value::Null);
            let data = page_data! {
                "pageTitle": "Migreren",
                "bodyClass": "on-special",
                "telling": telling,
                "fout": fout.clone(),
                "verslag": Value::Null,
                "bron": bron_kandidaat(site.as_ref()),
                "aliassen": alias_tekst(site.as_ref()),
                "movedTo": moved_to,
                "mig": mig,
                "stap": stap,
                "haalVerslag": Value::Null,
                "success": q_success,
                "error": q_error.or(fout),
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-migrate", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/migrate/pull`.
pub async fn pull(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Some(site_id) = site_ref.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
            .finish(&method, &hdrs);
    };
    let sid_c = site_id.clone();
    let slug = match state.db.run(move |conn| Ok(load_site_full(conn, &sid_c)?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned)))).await {
        Ok(Some(s)) => s,
        Ok(None) => {
            return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
                .finish(&method, &hdrs);
        }
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let opgegeven = body.get("bron").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let source_opt = (!opgegeven.is_empty()).then_some(opgegeven.as_str());
    let report = ingest_from_source(&state, &slug, source_opt).await;
    let ok = report.get("error").is_none_or(|v| !crate::ap::is_truthy(v));

    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let site = load_site_full(conn, &site_id)?;
            let (telling, _) = tellen(conn, &st.cfg, site.as_ref());
            let mig = Some(migration_status(conn, &slug));
            let stap = stappen(site.as_ref(), mig.as_ref());
            let bron = if !opgegeven.is_empty() { Some(opgegeven) } else { bron_kandidaat(site.as_ref()) };
            let moved_to = site.as_ref().and_then(|s| s.get("moved_to")).filter(|v| crate::ap::is_truthy(v)).cloned().unwrap_or(Value::Null);
            let data = page_data! {
                "pageTitle": "Migreren",
                "bodyClass": "on-special",
                "telling": telling,
                "fout": Value::Null,
                "verslag": Value::Null,
                "bron": bron,
                "aliassen": alias_tekst(site.as_ref()),
                "movedTo": moved_to,
                "mig": mig,
                "stap": stap,
                "haalVerslag": report,
                "success": ok.then_some("Opgehaald"),
                "error": Value::Null,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-migrate", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/migrate/aliases`.
pub async fn aliases(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Some(site_id) = site_ref.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
            .finish(&method, &hdrs);
    };
    let slug = match state.db.run(move |conn| Ok(load_site_full(conn, &site_id)?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned)))).await {
        Ok(Some(s)) => s,
        _ => {
            return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
                .finish(&method, &hdrs);
        }
    };
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let raw = body.get("ap_aliases").map(js::to_js_string).unwrap_or_default();
    let list = match parse_ap_aliases(&state.cfg, &raw, &actor_id(&base, &slug)).await {
        Ok(l) => l,
        Err(e) => {
            let msg = format!("Onbruikbaar adres: {e}");
            return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component(&msg)), &hdrs)
                .finish(&method, &hdrs);
        }
    };
    let json_list = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
    let n = list.len();
    let res = state
        .db
        .run(move |conn| conn.execute("UPDATE sites SET ap_aliases = ? WHERE slug = ?", params![json_list, slug]))
        .await;
    if let Err(e) = res {
        return respond(&state, Err(e), &method, &hdrs);
    }
    let msg = if n > 0 {
        format!("{n} adres(sen) opgeslagen als jouw vorige account.")
    } else {
        "Aliassen leeggemaakt.".into()
    };
    Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?success={}", js::encode_uri_component(&msg)), &hdrs)
        .finish(&method, &hdrs)
}

/// `GET /admin/migrate/export`.
pub async fn export(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Some(site_id) = site_ref.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
            .finish(&method, &hdrs);
    };
    let cfg = state.cfg.clone();
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Result<(String, Vec<u8>), String>> {
            let Some(site) = load_site_full(conn, &site_id)? else {
                return Ok(Err("Geen site".into()));
            };
            let slug = site.get("slug").and_then(Value::as_str).unwrap_or("").to_owned();
            let files = match build_archive(conn, &cfg, &slug, false) {
                Ok(f) => f,
                Err(e) => return Ok(Err(format!("Exporteren mislukt: {e}"))),
            };
            let zip = match zip_bytes(&files) {
                Ok(z) => z,
                Err(e) => return Ok(Err(format!("Exporteren mislukt: {e}"))),
            };
            if (zip.len() as u64) > MAX_EXPORT {
                return Ok(Err(format!(
                    "Het archief is {} en dat is te groot voor de webinterface. Gebruik scripts/export-archive.mjs op de server.",
                    mb(zip.len() as u64)
                )));
            }
            let day = jiff::Timestamp::now().to_string().chars().take(10).collect::<String>();
            let name = format!("klonkt-{slug}-{day}.zip");
            Ok(Ok((name, zip)))
        })
        .await;
    match res {
        Ok(Ok((name, bytes))) => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/zip")
            .header(CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))
            .header(CACHE_CONTROL, "private, no-store")
            .body(axum::body::Body::from(bytes))
            .unwrap(),
        Ok(Err(msg)) => Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component(&msg)), &hdrs)
            .finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/migrate/import`.
pub async fn import(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Some(site_id) = site_ref.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component("Geen site")), &hdrs)
            .finish(&method, &hdrs);
    };

    let req = Request::from_parts(parts, raw_body);
    let mut mp = match Multipart::from_request(req, &state).await {
        Ok(m) => m,
        Err(e) => {
            let msg = format!("Importeren mislukt: {e}");
            return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component(&msg)), &hdrs)
                .finish(&method, &hdrs);
        }
    };

    let mut file_name = String::new();
    let mut file_buf: Vec<u8> = Vec::new();
    let mut echt = false;
    let mut overschrijf = false;

    while let Ok(Some(mut field)) = mp.next_field().await {
        let name = field.name().unwrap_or("").to_owned();
        if name == "archief" && field.file_name().is_some() {
            file_name = field.file_name().unwrap_or("").to_owned();
            while let Ok(Some(chunk)) = field.chunk().await {
                if file_buf.len() + chunk.len() > MAX_UPLOAD {
                    let msg = "Archief te groot (max 512 MB)".to_owned();
                    return Reply::redirect(StatusCode::FOUND, &format!("/admin/migrate?error={}", js::encode_uri_component(&msg)), &hdrs)
                        .finish(&method, &hdrs);
                }
                file_buf.extend_from_slice(&chunk);
            }
        } else if name == "echt" {
            if let Ok(text) = field.text().await {
                echt = text.trim() == "1";
            }
        } else if name == "overschrijf"
            && let Ok(text) = field.text().await
        {
            overschrijf = text.trim() == "1";
        }
    }

    if file_buf.is_empty() {
        return Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/migrate?error={}", js::encode_uri_component("Geen bestand ontvangen")),
            &hdrs,
        )
        .finish(&method, &hdrs);
    }

    let total_bytes = file_buf.len() as u64;
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let site = load_site_full(conn, &site_id)?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("").to_owned();
            let mut verslag: Option<Value> = None;
            let mut fout: Option<String> = None;
            match read_archive_zip(&file_buf) {
                Ok(files) => match import_archive(conn, &st.cfg, &files, &slug, !echt, overschrijf) {
                    Ok(mut r) => {
                        r.insert("echt".into(), json!(echt));
                        r.insert("overschrijf".into(), json!(overschrijf));
                        r.insert("bestand".into(), json!(file_name));
                        r.insert("bytes".into(), json!(total_bytes));
                        verslag = Some(Value::Object(r));
                    }
                    Err(e) => fout = Some(e),
                },
                Err(e) => fout = Some(e),
            }
            let (telling, _) = tellen(conn, &st.cfg, site.as_ref());
            let mig = Some(migration_status(conn, &slug));
            let stap = stappen(site.as_ref(), mig.as_ref());
            let moved_to = site.as_ref().and_then(|s| s.get("moved_to")).filter(|v| crate::ap::is_truthy(v)).cloned().unwrap_or(Value::Null);
            let success = (echt && verslag.is_some() && fout.is_none()).then_some("Archief geïmporteerd");
            let error = fout.map(|f| format!("Importeren mislukt: {f}"));
            let data = page_data! {
                "pageTitle": "Migreren",
                "bodyClass": "on-special",
                "telling": telling,
                "fout": Value::Null,
                "bron": bron_kandidaat(site.as_ref()),
                "aliassen": alias_tekst(site.as_ref()),
                "movedTo": moved_to,
                "mig": mig,
                "stap": stap,
                "haalVerslag": Value::Null,
                "verslag": verslag,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-migrate", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}
