//! Updates (alleen god): `src/routes/admin-updates.js` (`/admin/updates`, `/admin/updates/run`).

use std::path::PathBuf;
use std::process::Stdio;

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{Value, json};

use super::admin_common::{Gate, access};
use super::{query_param, respond};
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::render::render_page;
use crate::session::Session;
use crate::{js, page_data};

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn app_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn git_dir(cfg: &Config) -> PathBuf {
    cfg.git_dir.clone().unwrap_or_else(|| home_dir().join("git-repos/prutfolio.git"))
}

fn update_script(cfg: &Config) -> PathBuf {
    cfg.update_script.clone().unwrap_or_else(|| home_dir().join("bin/klonkt-self-update.sh"))
}

fn is_android() -> bool {
    cfg!(target_os = "android") || std::path::Path::new("/data/data/com.termux/files/usr/bin").exists()
}

fn local_app_version() -> Option<String> {
    let text = std::fs::read_to_string(app_dir().join("package.json")).ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .get("version")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn run_git(cfg: &Config, is_checkout: bool, args: &[&str]) -> Option<String> {
    let app = app_dir();
    let gd = git_dir(cfg);
    let mut cmd = std::process::Command::new("git");
    if is_checkout {
        cmd.arg("-C").arg(&app);
    } else {
        cmd.arg("--git-dir").arg(&gd);
    }
    let out = cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// `GET /admin/updates`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());

    let cfg = state.cfg.clone();
    let info = tokio::task::spawn_blocking(move || {
        let app = app_dir();
        let is_checkout = app.join(".git").exists();
        let checkout_branch = if is_checkout {
            run_git(&cfg, true, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| !b.is_empty() && b != "HEAD")
        } else {
            None
        };
        let branch = cfg.branch.clone().or_else(|| checkout_branch.clone()).unwrap_or_else(|| "main".into());
        let remote_ref = if is_checkout {
            if cfg.branch.is_none()
                && let Some(ref b) = checkout_branch
                && let Some(line) = run_git(&cfg, true, &["for-each-ref", "--format=%(upstream:short)", &format!("refs/heads/{b}")])
                && !line.is_empty()
            {
                line
            } else {
                format!("origin/{branch}")
            }
        } else {
            branch.clone()
        };

        let cur = cfg.revision.clone();
        let latest = run_git(&cfg, is_checkout, &["rev-parse", &remote_ref]);
        let current_sha = cur.as_deref().map(|s| s.chars().take(8).collect::<String>());
        let latest_sha = latest.as_deref().map(|s| s.chars().take(8).collect::<String>());
        let up_to_date = cur.is_some() && latest.is_some() && cur == latest;
        let can_check = latest.is_some();
        let can_self_update = update_script(&cfg).exists();
        let current_desc = cur
            .as_deref()
            .and_then(|c| run_git(&cfg, is_checkout, &["log", "-1", "--format=%s · %cd", "--date=short", c]));
        let latest_desc = latest
            .as_deref()
            .and_then(|_| run_git(&cfg, is_checkout, &["log", "-1", "--format=%s · %cd", "--date=short", &remote_ref]));
        let behind = if cur.is_some() && latest.is_some() && !up_to_date {
            run_git(&cfg, is_checkout, &["rev-list", "--count", &format!("{}..{remote_ref}", cur.as_deref().unwrap_or(""))])
        } else {
            None
        };
        let changes: Vec<Value> = run_git(&cfg, is_checkout, &["log", "-5", "--format=%s\x1f%cd", "--date=short", &remote_ref])
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| match l.split_once('\x1f') {
                Some((m, d)) => json!({ "msg": m, "date": d }),
                None => json!({ "msg": l, "date": "" }),
            })
            .collect();
        let manual_command = (!can_self_update && is_checkout).then_some("sudo klonkt-update");
        (
            local_app_version(),
            current_sha,
            current_desc,
            latest_sha,
            latest_desc,
            up_to_date,
            can_check,
            can_self_update,
            manual_command,
            behind,
            changes,
        )
    })
    .await;

    let Ok((app_ver, cur_sha, cur_desc, lat_sha, lat_desc, up_to_date, can_check, can_self_update, manual_command, behind, changes)) = info else {
        return Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("updates error").finish(&page.method, &page.headers);
    };
    let st = state.clone();
    let p = page.clone();
    let android = is_android();
    let res = state
        .db
        .run(move |conn| {
            let data = page_data! {
                "pageTitleKey": "admin.t_updates",
                "bodyClass": "on-admin",
                "appVersion": app_ver,
                "currentSha": cur_sha,
                "currentDesc": cur_desc,
                "latestSha": lat_sha,
                "latestDesc": lat_desc,
                "upToDate": up_to_date,
                "canCheck": can_check,
                "canSelfUpdate": can_self_update || android,
                "manualCommand": manual_command,
                "behind": behind,
                "changes": changes,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-updates", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/updates/run`.
pub async fn run_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let script = update_script(&state.cfg);
    if !is_android() && !script.exists() {
        return Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/updates?error={}", js::encode_uri_component("In-app updaten is hier niet beschikbaar — werk bij met `klonkt-update` op de server.")),
            &page.headers,
        )
        .finish(&page.method, &page.headers);
    }
    let spawned = if is_android() {
        std::process::Command::new("bash")
            .args(["-c", "klonkt-update >> \"$HOME/klonkt-update.log\" 2>&1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    } else {
        std::process::Command::new("bash")
            .arg(&script)
            .arg(app_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    match spawned {
        Ok(_) => Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/updates?success={}", js::encode_uri_component("Bijwerken gestart — de site herstart over ~10 seconden. Ververs daarna deze pagina.")),
            &page.headers,
        )
        .finish(&page.method, &page.headers),
        Err(e) => Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/updates?error={}", js::encode_uri_component(&format!("Kon update niet starten: {e}"))),
            &page.headers,
        )
        .finish(&page.method, &page.headers),
    }
}
