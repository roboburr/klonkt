//! Updates (alleen god): `src/routes/admin-updates.js` (`/admin/updates`, `/admin/updates/run`).

use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Extension, Request, State};
use axum::http::{HeaderName, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};

use super::admin_common::{Gate, access};
use super::{query_param, respond};
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::render::{PageRequest, render_page, render_partial};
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
    let mut cmd = if args.first() == Some(&"ls-remote") {
        let mut cmd = std::process::Command::new("timeout");
        cmd.args(["5s", "git"]).env("GIT_TERMINAL_PROMPT", "0");
        cmd
    } else {
        std::process::Command::new("git")
    };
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

const PHASES: [&str; 8] = ["checking", "staging", "waiting_build", "building", "trial", "backup", "switching", "verifying"];

fn now_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

/// Alleen bekende voortgangsvelden worden aan de ingelogde beheerder getoond.
/// Het bestand staat in de private data van de instance en de updater vervangt
/// het atomair. Een gestopte heartbeat betekent dat er geen actieve update meer is.
fn update_progress(cfg: &Config) -> Value {
    let Some(path) = cfg.update_status.as_ref() else { return Value::Null };
    let mut bytes = Vec::new();
    let value = std::fs::File::open(path).ok()
        .and_then(|f| f.take(16 * 1024).read_to_end(&mut bytes).ok())
        .and_then(|_| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    let allowed = |phase: &str| PHASES.contains(&phase) || matches!(phase, "rollback" | "ready" | "up_to_date" | "failed");
    let phase = value["phase"].as_str().filter(|p| allowed(p)).unwrap_or("idle");
    let active = PHASES.contains(&phase) || phase == "rollback";
    let now = now_seconds();
    let stale = active && !value["updatedAt"].as_i64().is_some_and(|updated| now.saturating_sub(updated) < 30);
    let end = value["finishedAt"].as_i64().unwrap_or(now);
    let elapsed = value["startedAt"].as_i64().map(|n| end.saturating_sub(n).max(0));
    let phase_elapsed = end.saturating_sub(value["phaseStartedAt"].as_i64().unwrap_or(end)).max(0);
    let remaining = |key: &str| {
        value[key].as_i64().filter(|&n| n >= 0 && n >= phase_elapsed).map(|n| n - phase_elapsed)
    };
    let completed = value["completed"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .filter(|p| PHASES.contains(p)).collect::<Vec<_>>();
    let running = active && !stale;
    let failed_phase = if stale { Some(phase) } else { value["failedPhase"].as_str().filter(|p| allowed(p)) };
    let phase_remaining = if running { remaining("phaseEstimate") } else { None };
    // Loopt de huidige fase uit over haar schatting, dan rekenen we alleen nog de
    // latere fasen mee. Op het omslagpunt is dat precies de oude resttijd, dus de
    // ring zakt nooit terug en blijft onder de 100%.
    let overrun = running && value["phaseEstimate"].as_i64().is_some_and(|n| n >= 0 && phase_elapsed > n);
    let total_remaining = match (value["totalEstimate"].as_i64(), value["phaseEstimate"].as_i64()) {
        (Some(total), Some(here)) if overrun && total >= here => Some(total - here),
        _ if overrun => None,
        _ if running => remaining("totalEstimate"),
        _ => None,
    };
    // Een percentage tonen we alleen als het op gemeten tijden rust. Zonder
    // schatting (eerste update, of wachten op het buildslot) draait de ring
    // onbepaald en toont hij de stap in plaats van een verzonnen getal.
    let percent = match phase {
        _ if stale => None,
        "ready" | "up_to_date" => Some(100),
        _ if running => total_remaining.map(|rest| {
            let spent = elapsed.unwrap_or(0);
            if spent + rest == 0 { 0 } else { (spent * 100 / (spent + rest)).clamp(1, 99) }
        }),
        _ => None,
    };
    let durations = value["durations"].as_object();
    let steps: Vec<Value> = PHASES.iter().enumerate().map(|(i, &step)| {
        let state = if failed_phase == Some(step) {
            "failed"
        } else if completed.contains(&step) {
            "done"
        } else if step == phase && running {
            "current"
        } else {
            "pending"
        };
        let seconds = match state {
            "done" => durations.and_then(|d| d.get(step)).and_then(Value::as_i64).filter(|&n| n >= 0),
            "current" => Some(phase_elapsed),
            _ => None,
        };
        json!({ "key": step, "n": i + 1, "state": state, "seconds": seconds, "time": seconds.map(short_duration) })
    }).collect();
    let step = PHASES.iter().position(|&p| p == phase || failed_phase == Some(p)).map(|i| i + 1);
    json!({
        "phase": if stale { "interrupted" } else { phase },
        "active": running,
        "completed": completed,
        "failedPhase": failed_phase,
        "elapsed": elapsed,
        "phaseElapsed": if running { Some(phase_elapsed) } else { None },
        "phaseRemaining": phase_remaining,
        "totalRemaining": total_remaining,
        "overrun": overrun,
        "percent": percent,
        "step": step,
        "steps": steps,
        "target": value["target"].as_str().filter(|s| (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())).map(|s| &s[..12]),
    })
}

/// Korte duur voor in de stappenlijst: `45s` of `2m 05s`. De eenheden zijn in
/// alle drie de talen hetzelfde.
fn short_duration(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 { format!("{s}s") } else { format!("{}m {:02}s", s / 60, s % 60) }
}

fn progress_lang(conn: &rusqlite::Connection, state: &AppState, page: &PageRequest) -> rusqlite::Result<&'static str> {
    let db_def = crate::settings::get(conn, "default_lang", "")?;
    let sess = page.session.as_ref().and_then(|s| s.get("lang"));
    let u_lang = page.user.as_ref().and_then(|u| u.get("lang")).and_then(Value::as_str);
    Ok(crate::i18n::resolve_lang_with(sess.as_ref(), u_lang, Some(&db_def), &state.cfg.default_lang, &page.headers))
}

/// Deze teksten horen alleen bij de Rust-updater, buiten de uit Node gemaakte taaltabel.
fn progress_copy(lang: &str) -> Value {
    let (heading, action, help, elapsed, estimate, phase_estimate, unknown, reload, phases, idle, ready, up_to_date, failed, interrupted, rollback) = match lang {
        "en" => (
            "Update progress", "Check and update", "The source build runs in the background. The current release stays active until the new release has been tested.",
            "Elapsed", "Estimated remaining", "Estimated remaining in this stage", "No reliable estimate yet", "Reload page for the current version",
            ["Check source revision", "Prepare release", "Wait for build lock", "Build Rust", "Test isolated copy", "Back up database", "Switch release", "Check live service"],
            "Ready to check for updates", "Update completed", "Already up to date", "Update failed", "Update process interrupted", "Restore previous release",
        ),
        "de" => (
            "Aktualisierungsfortschritt", "Prüfen und aktualisieren", "Der Quellcode-Build läuft im Hintergrund. Die aktuelle Version bleibt aktiv, bis die neue Version getestet wurde.",
            "Vergangen", "Geschätzte Restzeit", "Geschätzte Restzeit dieser Phase", "Noch keine verlässliche Schätzung", "Seite für die aktuelle Version neu laden",
            ["Quellrevision prüfen", "Release vorbereiten", "Auf Build-Sperre warten", "Rust bauen", "Isolierte Kopie testen", "Datenbank sichern", "Release wechseln", "Live-Dienst prüfen"],
            "Bereit zur Update-Prüfung", "Update abgeschlossen", "Bereits aktuell", "Update fehlgeschlagen", "Update-Prozess unterbrochen", "Vorheriges Release wiederherstellen",
        ),
        _ => (
            "Updatevoortgang", "Controleren en bijwerken", "De broncodebuild draait op de achtergrond. De huidige release blijft actief totdat de nieuwe release is getest.",
            "Verstreken", "Geschatte resterende tijd", "Geschatte resterende tijd van deze fase", "Nog geen betrouwbare schatting", "Ververs voor de actuele versie",
            ["Bronrevisie controleren", "Release voorbereiden", "Wachten op buildslot", "Rust bouwen", "Geïsoleerde kopie testen", "Database back-uppen", "Release wisselen", "Live-service controleren"],
            "Klaar om updates te controleren", "Update voltooid", "Al bijgewerkt", "Update mislukt", "Updateproces onderbroken", "Vorige release herstellen",
        ),
    };
    let mut labels: serde_json::Map<String, Value> = PHASES.into_iter().zip(phases).map(|(k, v)| (k.into(), json!(v))).collect();
    labels.extend([("idle", idle), ("ready", ready), ("up_to_date", up_to_date), ("failed", failed), ("interrupted", interrupted), ("rollback", rollback)].map(|(k, v)| (k.into(), json!(v))));
    let (completed_steps, target, requested, request_failed) = match lang {
        "en" => (
            "Steps completed", "Target revision", "Update requested. The progress will appear below.",
            "Could not start a new update. An update may already be running.",
        ),
        "de" => (
            "Abgeschlossene Phasen", "Zielrevision", "Update angefordert. Der Fortschritt wird unten angezeigt.",
            "Ein neues Update konnte nicht gestartet werden. Möglicherweise läuft bereits ein Update.",
        ),
        _ => (
            "Afgeronde fasen", "Doelrevisie", "Update aangevraagd. De voortgang verschijnt hieronder.",
            "Kon geen nieuwe update starten. Mogelijk draait er al een update.",
        ),
    };
    let (live, step_of, overrun, stopped_at, finished_in, total_time) = match lang {
        "en" => ("Live", "Step {n} of {total}", "Taking longer than usual", "Stopped at", "Finished in", "Total time"),
        "de" => ("Live", "Schritt {n} von {total}", "Dauert länger als üblich", "Angehalten bei", "Fertig in", "Gesamtdauer"),
        _ => ("Live", "Stap {n} van {total}", "Duurt langer dan gebruikelijk", "Gestopt bij", "Klaar in", "Totale duur"),
    };
    json!({"heading": heading, "action": action, "help": help, "elapsed": elapsed, "estimate": estimate,
        "phaseEstimate": phase_estimate, "unknown": unknown, "reload": reload, "labels": labels, "phases": PHASES,
        "completedSteps": completed_steps, "target": target, "requested": requested, "requestFailed": request_failed,
        "live": live, "stepOf": step_of, "overrun": overrun, "stoppedAt": stopped_at, "finishedIn": finished_in,
        "totalTime": total_time})
}

fn is_god(page: &PageRequest) -> bool {
    page.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god")
}

/// De poll bevat alleen de voortgang van deze instance, zonder logs of runtimeconfiguratie.
pub async fn status(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !is_god(&page) || state.cfg.update_status.is_none() {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers);
    }
    let progress = update_progress(&state.cfg);
    // De versiekaart is een momentopname van het draaiende proces en de GitHub-branch.
    // Na de geslaagde live-check herlaadt een open dashboard één keer zijn actuele versie
    // en assets. Het vorige faselabel komt uit het HTMX-fragment; een nieuwe pagina die
    // al in `ready` staat herlaadt zichzelf niet opnieuw.
    let previous_phase = page.headers.get("x-klonkt-updater-phase");
    let was_pending = previous_phase.and_then(|v| v.to_str().ok())
        .is_some_and(|phase| PHASES.contains(&phase) || matches!(phase, "idle" | "rollback" | "failed" | "interrupted" | "up_to_date"));
    let is_hx = page.headers.get("hx-request").and_then(|v| v.to_str().ok()) == Some("true");
    // Een nog open oude updater-pagina stuurt het faselabel niet mee en heeft
    // de nieuwe console-opmaak nog niet. Ververs ook die pagina één keer.
    if is_hx && (previous_phase.is_none() || (was_pending && progress["phase"].as_str() == Some("ready"))) {
        return Reply::new().cache_control("private, no-store")
            .set(HeaderName::from_static("hx-redirect"), "/admin/updates").end().finish(&page.method, &page.headers);
    }
    let st = state.clone();
    let p = page.clone();
    let res = state.db.run(move |conn| {
        let lang = progress_lang(conn, &st, &p)?;
        let data = page_data! {
            "updateProgress": progress,
            "progressCopy": progress_copy(lang),
            "canSelfUpdate": update_script(&st.cfg).exists(),
        };
        let reply = Reply::new().cache_control("private, no-store");
        Ok(match render_partial(conn, &st, "partials/admin-update-progress", lang, data) {
            Ok(html) => reply.send(html),
            Err(_) => reply.status(StatusCode::INTERNAL_SERVER_ERROR).end(),
        })
    }).await;
    respond(&state, res, &page.method, &page.headers)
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
        // De dev-updater gebruikt ondiepe, onveranderlijke checkouts. De lokale
        // tracking-ref komt overeen met de gebouwde release, ook als GitHub
        // intussen veranderd is; vraag de nieuwe branchkop daarom zonder fetch op.
        let latest = if cfg.update_status.is_some() && is_checkout {
            run_git(&cfg, true, &["ls-remote", "--exit-code", "origin", &format!("refs/heads/{branch}")])
                .and_then(|line| line.split_whitespace().next().map(str::to_owned))
                .filter(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        } else {
            run_git(&cfg, is_checkout, &["rev-parse", &remote_ref])
        };
        let latest_ref = if cfg.update_status.is_some() && is_checkout {
            latest.as_deref().unwrap_or(&remote_ref)
        } else {
            &remote_ref
        };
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
            .and_then(|_| run_git(&cfg, is_checkout, &["log", "-1", "--format=%s · %cd", "--date=short", latest_ref]));
        let behind = if cur.is_some() && latest.is_some() && !up_to_date {
            run_git(&cfg, is_checkout, &["rev-list", "--count", &format!("{}..{latest_ref}", cur.as_deref().unwrap_or(""))])
        } else {
            None
        };
        let changes: Vec<Value> = run_git(&cfg, is_checkout, &["log", "-5", "--format=%s\x1f%cd", "--date=short", latest_ref])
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
    let rust_updater = is_god(&page) && state.cfg.update_status.is_some();
    let progress = if rust_updater { update_progress(&state.cfg) } else { Value::Null };
    let res = state
        .db
        .run(move |conn| {
            let progress_copy = if rust_updater { progress_copy(progress_lang(conn, &st, &p)?) } else { Value::Null };
            let data = page_data! {
                "pageTitleKey": "admin.t_updates",
                // Alleen de Rust-console heeft de module; de Node-weergave blijft gelijk.
                "pageJs": if rust_updater { Some("admin-updates") } else { None },
                "rustUpdater": rust_updater,
                "privatePage": rust_updater,
                "updateProgress": progress,
                "progressCopy": progress_copy,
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
    if state.cfg.update_status.is_some() && !is_god(&page) {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers);
    }
    let script = update_script(&state.cfg);
    if !is_android() && !script.exists() {
        return Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/updates?error={}", js::encode_uri_component("In-app updaten is hier niet beschikbaar — werk bij met `klonkt-update` op de server.")),
            &page.headers,
        )
        .finish(&page.method, &page.headers);
    }
    if !is_android() && state.cfg.update_status.is_some() {
        let result = tokio::task::spawn_blocking(move || {
            std::process::Command::new("bash").arg(script).arg(app_dir())
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()
        }).await;
        let message = if matches!(result, Ok(Ok(status)) if status.success()) {
            ("success", "Update aangevraagd. De voortgang verschijnt hieronder.")
        } else {
            ("error", "Kon geen nieuwe update starten. Mogelijk draait er al een update.")
        };
        return Reply::redirect(StatusCode::FOUND,
            &format!("/admin/updates?{}={}", message.0, js::encode_uri_component(message.1)),
            &page.headers).finish(&page.method, &page.headers);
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
