//! Een eigen video in een post, van upload tot volger (shaer-3y5a.1), uit
//! test/video-posts.test.js en test/video-archief.test.js. Met echte bestanden
//! uit ffmpeg: een video van een telefoon met HDR en een plek, een die al goed
//! is, en iets dat geen video is. Zonder ffmpeg slaat de eerste toets over.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{FORM, HASH, TestApp, TestResponse, cookie, enc};
use serde_json::{Value, json};

const PLEK: &str = "+52.0907+005.1214/";
const HOST: &str = "klonkt.test";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("videos-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn ff(bin: &Path, args: &[&str]) {
    let r = Command::new(bin).args(["-hide_banner", "-loglevel", "error", "-y"]).args(args).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}

fn info(bin: &Path, file: &Path) -> String {
    String::from_utf8_lossy(&Command::new(bin).arg("-hide_banner").arg("-i").arg(file).output().unwrap().stderr).into_owned()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

struct Maker<'a> {
    t: &'a TestApp,
    cookie: String,
}

impl Maker<'_> {
    async fn req(&self, method: &str, uri: &str, headers: &[(&str, &str)], body: Body, anon: bool) -> TestResponse {
        let mut b = Request::builder().method(method).uri(uri).header("host", HOST).header("origin", "http://klonkt.test");
        if !anon {
            b = b.header("cookie", &self.cookie);
        }
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let mut req = b.body(body).unwrap();
        req.extensions_mut().insert(ConnectInfo("203.0.113.9:40000".parse::<std::net::SocketAddr>().unwrap()));
        self.t.request(req).await
    }

    async fn get(&self, uri: &str) -> TestResponse {
        self.req("GET", uri, &[], Body::empty(), false).await
    }

    async fn anon(&self, uri: &str) -> TestResponse {
        self.req("GET", uri, &[], Body::empty(), true).await
    }

    async fn begin(&self, size: u64, name: &str) -> TestResponse {
        let body = json!({ "name": name, "size": size }).to_string();
        self.req("POST", "/posts/video-upload", &[("content-type", "application/json")], Body::from(body), false).await
    }

    async fn chunk(&self, id: &str, offset: u64, body: Body) -> TestResponse {
        let o = offset.to_string();
        let h = [("upload-offset", o.as_str()), ("content-type", "application/offset+octet-stream")];
        self.req("PATCH", &format!("/posts/video-upload/{id}"), &h, body, false).await
    }

    async fn stand(&self, id: &str) -> Value {
        self.get(&format!("/posts/video-upload/{id}")).await.json()
    }

    async fn upload(&self, file: &Path) -> Value {
        let bytes = std::fs::read(file).unwrap();
        let up = self.begin(bytes.len() as u64, &file.file_name().unwrap().to_string_lossy()).await.json();
        let r = self.chunk(up["id"].as_str().unwrap(), 0, Body::from(bytes)).await;
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    async fn ready(&self, id: &str) -> Value {
        for _ in 0..1200 {
            let s = self.stand(id).await;
            if s["status"] == "ready" || s["status"] == "failed" {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("te lang gewacht op {id}");
    }

    async fn place(&self, fields: &[(&str, &str)]) {
        let mut body: Vec<String> = ["status=published", "type=video", "language=nl"].map(str::to_owned).to_vec();
        body.extend(fields.iter().map(|(k, v)| format!("{k}={}", enc(v))));
        let r = self.req("POST", "/posts/create", &[FORM], Body::from(body.join("&")), false).await;
        assert!(r.status.as_u16() < 400, "{} {}", r.status, r.body);
    }

    fn post(&self, slug: &str) -> (String, String) {
        let conn = self.t.db.conn().unwrap();
        conn.query_row("SELECT id, status FROM posts WHERE slug = ?", [slug], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    }
}

fn tag(v: &Value) -> String {
    format!(r#"<p><video controls playsinline preload="metadata" poster="{}" src="{}"></video></p>"#, v["poster"].as_str().unwrap(), v["url"].as_str().unwrap())
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn een_video_uit_de_webeditor() {
    let Some(bin) = klonkt::media_privacy::ffmpeg_bin() else {
        eprintln!("geen ffmpeg: overgeslagen");
        return;
    };
    let d = dir("editor");
    let p = |f: &str| d.0.join(f);
    let (telefoon_f, liggend_f, staand_f) = (p("telefoon.mov"), p("liggend.mp4"), p("staand.mov"));
    let location = format!("location={PLEK}");
    ff(bin, &["-f", "lavfi", "-i", "testsrc2=s=2560x1440:r=30:d=3", "-f", "lavfi", "-i", "sine=d=3", "-vf", "format=yuv420p10le", "-c:v", "libx265", "-preset", "ultrafast",
        "-x265-params", "log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc", "-color_primaries", "bt2020", "-color_trc", "arib-std-b67", "-colorspace", "bt2020nc",
        "-tag:v", "hvc1", "-c:a", "pcm_s16le", "-metadata", &location, telefoon_f.to_str().unwrap()]);
    ff(bin, &["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=4", "-f", "lavfi", "-i", "sine=d=4", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-metadata", &location, liggend_f.to_str().unwrap()]);
    ff(bin, &["-display_rotation", "90", "-i", liggend_f.to_str().unwrap(), "-c", "copy", "-metadata", &location, staand_f.to_str().unwrap()]);
    assert!(contains(&std::fs::read(&telefoon_f).unwrap(), b"52.0907"), "de proefbestanden dragen een plek");

    let media = p("media");
    let t = TestApp::new(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("SESSION_SECRET", &"x".repeat(40)),
        ("MEDIA_PATH", media.to_str().unwrap()),
        ("VIDEO_MAX_MB", "20"),
        ("VIDEO_SITE_MB", "40"),
        ("KLONKT_PREMIUM_ENABLED", "off"),
    ]);
    let video_dir = p("video");
    assert_eq!(t.cfg.video_path, video_dir, "standaard naast de mediamap");
    t.exec(&format!("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'maker', 'm@t', '{HASH}', 'god')"), []);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'maker', 'Maker', 'u1', 1)", []);
    let login = t.send("POST", "/auth/login", &[FORM, ("host", HOST)], "username=maker&password=geheim").await;
    let m = Maker { t: &t, cookie: cookie(&login) };
    let files = || std::fs::read_dir(&video_dir).map(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>()).unwrap_or_default();

    // Alleen de maker, en niet meer dan er past.
    let r = m.req("POST", "/posts/video-upload", &[("content-type", "application/json")], Body::from(r#"{"size":5}"#), true).await;
    assert_eq!((r.status.as_u16(), r.header("cache-control")), (401, Some("no-store")));
    assert_eq!(m.begin(0, "x").await.status, 400);
    let groot = m.begin(21 * 1024 * 1024, "x").await;
    assert_eq!((groot.status.as_u16(), groot.json()), (413, json!({ "error": "too_large", "limit": 20 * 1024 * 1024 })));
    let (a, b) = (m.begin(20 * 1024 * 1024, "a").await.json(), m.begin(20 * 1024 * 1024, "b").await.json());
    assert_eq!(m.begin(1000, "c").await.json()["error"], "site_full", "wat nog binnenkomt telt al mee");
    for v in [&a, &b] {
        assert_eq!(m.req("DELETE", &format!("/posts/video-upload/{}", s(v, "id")), &[], Body::empty(), false).await.status, 200);
    }
    assert_eq!(files(), Vec::<String>::new());

    // Gaat na een haperende verbinding verder waar hij was.
    let bytes = std::fs::read(&telefoon_f).unwrap();
    let up = m.begin(bytes.len() as u64, "telefoon.mov").await.json();
    assert_eq!((s(&up, "status"), up["offset"].as_u64(), up["chunk"].as_u64()), ("uploading", Some(0), Some(8 * 1024 * 1024)));
    let id = s(&up, "id").to_owned();
    let deel = bytes.len() / 3;
    assert_eq!(m.chunk(&id, 0, Body::from(bytes[..deel].to_vec())).await.json()["offset"].as_u64(), Some(deel as u64));
    let half = bytes[deel..deel + 5000].to_vec();
    let broken = futures_util::stream::iter(vec![Ok::<_, std::io::Error>(half), Err(std::io::Error::other("weg"))]);
    let r = m.chunk(&id, deel as u64, Body::from_stream(broken)).await;
    assert_eq!(r.json(), json!({ "error": "interrupted" }));
    let nu = m.stand(&id).await["offset"].as_u64().unwrap();
    assert_eq!(nu, (deel + 5000) as u64, "wat binnen is blijft staan");
    let mis = m.chunk(&id, deel as u64, Body::from(bytes[deel..].to_vec())).await;
    assert_eq!((mis.status.as_u16(), mis.json()["offset"].as_u64()), (409, Some(nu)), "de server zegt waar hij is");
    let mut extra = bytes[nu as usize..].to_vec();
    extra.extend_from_slice(b"extra");
    assert_eq!(m.chunk(&id, nu, Body::from(extra)).await.status, 413, "meer dan aangekondigd komt er niet in");
    let nog = m.stand(&id).await["offset"].as_u64().unwrap();
    let r = m.chunk(&id, nog, Body::from(bytes[nog as usize..].to_vec())).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let telefoon = r.json();
    assert_ne!(telefoon["status"], "uploading");
    assert_eq!(m.get(&format!("/media/video/{id}.upload")).await.status, 404, "het origineel is nooit op te vragen");

    // De post wacht op zijn video en gaat dan vanzelf live.
    m.place(&[("title", "Telefoon"), ("content", &format!("<p>Kijk.</p>{}", tag(&telefoon)))]).await;
    let (post_id, status) = m.post("telefoon");
    assert_eq!(status, "scheduled");
    let wacht = m.get("/telefoon").await.body;
    assert!(wacht.contains(r#"class="video-wait" role="status">"#) && wacht.contains("vanzelf live"), "{wacht}");
    let bezoeker = m.anon("/telefoon").await.body;
    assert!(!bezoeker.contains("video-wait") && !bezoeker.contains("Kijk."), "een bezoeker ziet nog niets");
    assert_eq!(m.ready(&id).await["status"], "ready");
    assert_eq!(m.post("telefoon").1, "published");
    let note = m.req("GET", &format!("/ap/notes/{post_id}"), &[("accept", "application/activity+json")], Body::empty(), true).await.json();
    let url = format!("http://klonkt.test/media/video/{id}.mp4");
    assert_eq!(
        note["attachment"],
        json!([{ "type": "Video", "mediaType": "video/mp4", "url": url, "icon": { "type": "Image", "url": format!("{url}.poster.jpg") }, "duration": "PT3S", "width": 1920, "height": 1080 }])
    );
    assert!(!s(&note, "content").contains("<video"));

    // Speelt overal, begint meteen, en vertelt niet waar hij gemaakt is.
    let r = m.req("GET", s(&telefoon, "url"), &[("range", "bytes=0-99")], Body::empty(), true).await;
    assert_eq!((r.status.as_u16(), r.header("content-type"), r.bytes.len()), (206, Some("video/mp4"), 100));
    assert_eq!(r.header("cache-control"), Some("public, max-age=31536000, immutable"));
    let file = video_dir.join(format!("{id}.mp4"));
    let (bytes, wat) = (std::fs::read(&file).unwrap(), info(bin, &file));
    assert!(regex::Regex::new(r"Video: h264 .*yuv420p\(tv, .*bt709.*1920x1080").unwrap().is_match(&wat), "{wat}");
    assert!(wat.contains("Audio: aac"));
    let at = |n: &[u8]| bytes.windows(4).position(|w| w == n).unwrap();
    assert!(at(b"moov") < at(b"mdat"), "de inhoudsopgave staat vooraan");
    assert!(!contains(&bytes, b"52.0907") && !wat.to_lowercase().contains("location"));
    assert_eq!(m.anon(s(&telefoon, "poster")).await.header("content-type"), Some("image/jpeg"));
    let html = m.anon("/telefoon").await.body;
    assert!(regex::Regex::new(&format!(r#"<video width="1920" height="1080"[^>]*src="/media/video/{id}.mp4""#)).unwrap().is_match(&html), "{html}");
    assert!(!video_dir.join(format!("{id}.upload")).exists());

    // Wat al goed is wordt niet opnieuw gecodeerd, en staand blijft staand.
    let staand = m.upload(&staand_f).await;
    let sid = s(&staand, "id").to_owned();
    assert_eq!(m.ready(&sid).await["status"], "ready");
    let maat: (i64, i64) = t.db.conn().unwrap().query_row("SELECT width, height FROM videos WHERE id = ?", [&sid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(maat, (360, 640));
    assert!(!contains(&std::fs::read(video_dir.join(format!("{sid}.mp4"))).unwrap(), b"52.0907"));
    let beeld = |f: &Path| Command::new(bin).args(["-loglevel", "error", "-i"]).arg(f).args(["-map", "0:v", "-c", "copy", "-f", "md5", "-"]).output().unwrap().stdout;
    assert_eq!(beeld(&video_dir.join(format!("{sid}.mp4"))), beeld(&staand_f));

    // In een betaalde post alleen met een kaartje.
    assert_eq!(m.anon(s(&staand, "url")).await.status, 403, "nog in geen enkele post");
    assert_eq!(m.get(s(&staand, "url")).await.status, 200, "de maker wel");
    m.place(&[("title", "Betaald"), ("content", &format!("<p>Teaser.</p>{}", tag(&staand))), ("paid", "1"), ("paid_min_eur", "5")]).await;
    let (paid_id, _) = m.post("betaald");
    let note = m.req("GET", &format!("/ap/notes/{paid_id}"), &[("accept", "application/activity+json")], Body::empty(), true).await;
    assert!(!note.body.contains(&sid));
    for pad in [
        s(&staand, "url").to_owned(),
        s(&staand, "poster").to_owned(),
        format!("/media/thumb/480/video/{sid}.mp4"),
        format!("/media/avatars/..%2fvideo%2f{sid}.mp4"),
        format!("/media/avatars/..%2f..%2fvideo%2f{sid}.mp4"),
        format!("/media/Video/{sid}.mp4"),
    ] {
        let mut r = m.anon(&pad).await;
        // Node volgt de omleiding (`redirect: 'follow'`).
        if r.status.is_redirection() {
            let to = r.header("location").unwrap().to_owned();
            r = m.anon(&to).await;
        }
        assert!(r.status.as_u16() >= 400, "{pad}: {}", r.status);
    }
    for pad in ["/betaald", "/"] {
        assert!(!m.anon(pad).await.body.contains(&sid), "{pad}");
    }
    let page = m.get("/betaald").await.body;
    let kaart = regex::Regex::new(r#"src="(/media/video/[^"]+)""#).unwrap().captures(&page).unwrap()[1].replace("&amp;", "&");
    let goed = m.anon(&kaart).await;
    assert_eq!((goed.status.as_u16(), goed.header("cache-control")), (200, Some("private, max-age=3600")));
    let open = regex::Regex::new(r"s=.*").unwrap().replace(&kaart.replace(&sid, &id), "s=x").into_owned();
    assert_eq!(m.anon(&open).await.status, 200, "een open video heeft geen kaartje nodig");
    let e: i64 = regex::Regex::new(r"e=(\d+)").unwrap().captures(&kaart).unwrap()[1].parse().unwrap();
    assert_eq!(m.anon(&kaart.replace(&format!("e={e}"), &format!("e={}", e + 43200))).await.status, 403, "zelf verlengen kan niet");
    assert_eq!(m.anon(&kaart.replace(&format!("e={e}"), "e=1700000000")).await.status, 403);

    // Een nieuwe video haalt een post die al live is niet offline.
    let bezig = m.upload(&telefoon_f).await;
    let r = m.req("POST", "/posts/telefoon/save", &[FORM], Body::from(format!("title=Telefoon&status=published&language=nl&content={}", enc(&(tag(&telefoon) + &tag(&bezig))))), false).await;
    assert!(r.status.as_u16() < 400, "{}", r.body);
    assert_eq!(m.post("telefoon").1, "published");
    assert_eq!(m.ready(s(&bezig, "id")).await["status"], "ready");
    let note = m.req("GET", &format!("/ap/notes/{post_id}"), &[("accept", "application/activity+json")], Body::empty(), true).await.json();
    let urls: Vec<&str> = note["attachment"].as_array().unwrap().iter().map(|a| a["url"].as_str().unwrap()).collect();
    assert_eq!(urls, [url.clone(), format!("http://klonkt.test{}", s(&bezig, "url"))]);

    // Na een herstart gaat het omzetten verder, en halve bestanden gaan weg.
    let v = m.begin(bytes.len() as u64, "telefoon.mov").await.json();
    let vid = s(&v, "id").to_owned();
    std::fs::write(video_dir.join(format!("{vid}.upload")), std::fs::read(&telefoon_f).unwrap()).unwrap();
    t.exec("UPDATE videos SET status = 'converting', upload_size = ? WHERE id = ?", rusqlite::params![std::fs::metadata(&telefoon_f).unwrap().len() as i64, vid]);
    std::fs::write(video_dir.join(format!("{vid}.999.tmp.mp4")), b"half").unwrap();
    m.place(&[("title", "Herstart"), ("content", &tag(&v))]).await;
    assert_eq!(m.post("herstart").1, "scheduled");
    klonkt::video_converter::start_video_queue(klonkt::AppState::new(t.cfg.clone(), t.db.clone()));
    assert_eq!(m.ready(&vid).await["status"], "ready");
    assert_eq!(m.post("herstart").1, "published");
    assert_eq!(files().iter().filter(|f| f.contains("tmp") || f.ends_with("upload")).count(), 0);

    // Wat geen video is wordt een concept, en neemt geen ruimte in.
    std::fs::write(p("nep.mp4"), "dit is geen video".repeat(500)).unwrap();
    let nep = m.upload(&p("nep.mp4")).await;
    m.place(&[("title", "Nep"), ("content", &tag(&nep))]).await;
    assert_eq!(m.ready(s(&nep, "id")).await["status"], "failed");
    assert_ne!(m.post("nep").1, "scheduled");
    assert!(m.get("/nep").await.body.contains(r#"class="video-wait""#));
    assert!(files().iter().all(|f| !f.starts_with(s(&nep, "id"))));

    // Beheer: gebruikte video's blijven, de rest mag weg.
    let los = m.upload(&staand_f).await;
    let lid = s(&los, "id").to_owned();
    m.ready(&lid).await;
    let html = m.get("/admin/media/videos").await.body;
    assert!(html.contains(&lid) && html.contains(&id) && html.contains(" GB"), "{html}");
    let weg = |id: &str| {
        let body = json!({ "file": format!("{id}.mp4") }).to_string();
        m.req("POST", "/admin/media/videos/delete", &[("content-type", "application/json")], Body::from(body), false)
    };
    assert_eq!(weg(&id).await.status, 409);
    assert_eq!(weg(&lid).await.status, 200);
    assert!(files().iter().all(|f| !f.starts_with(&lid)));
    assert_eq!(m.stand(&lid).await["error"], "not_found");
}

#[test]
fn een_pad_onder_media_komt_nooit_buiten_zijn_eigen_map_uit() {
    let d = dir("pad");
    let media = d.0.join("media");
    let cfg = common::config(&[("MEDIA_PATH", media.to_str().unwrap()), ("VIDEO_PATH", "")]);
    let root = d.0.join("video");
    assert_eq!(cfg.video_path, root);
    let id = "11111111-2222-3333-4444-555555555555";
    let f = |p: &str| klonkt::archive_export::media_file(&cfg, p);
    assert_eq!(f(&format!("/media/video/{id}.mp4")), Some(root.join(format!("{id}.mp4"))));
    assert_eq!(f("/media/post-images/a.png"), Some(media.join("post-images/a.png")));
    for p in ["/media/video/../db.sqlite", "/media/video/%2e%2e/db.sqlite", "/media/../video/x.mp4", "/media/avatars/%2e%2e/%2e%2e/video/x.mp4", "/media/video/", "/media/%zz", "/anders/x", ""] {
        assert_eq!(f(p), None, "{p}");
    }
}

#[test]
fn video_en_poster_gaan_heen_en_terug() {
    let d = dir("archief");
    let media = d.0.join("media");
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "https://k.test"), ("MEDIA_PATH", media.to_str().unwrap()), ("KLONKT_PREMIUM_ENABLED", "off")]);
    let root = t.cfg.video_path.clone();
    let id = "11111111-2222-3333-4444-555555555555";
    let url = format!("/media/video/{id}.mp4");
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'me', 'u@example.test', 'x', 'god')", []);
    t.exec("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'me', 'Maker', 1)", []);
    let content = format!(r#"<p>Kijk</p><p><video controls poster="{url}.poster.jpg" src="{url}"></video></p>"#);
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, created_at, published_at, paid) VALUES ('p', 's', 'u', 'film', 'Film', ?, 'published', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
        [&content],
    );
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(format!("{id}.mp4")), "de film").unwrap();
    std::fs::write(root.join(format!("{id}.mp4.poster.jpg")), "het beeld").unwrap();

    let conn = t.db.conn().unwrap();
    let files = klonkt::archive_export::build_archive(&conn, &t.cfg, "me", false).unwrap();
    let files = files
        .into_iter()
        .map(|(k, v)| match v {
            klonkt::archive_export::ExportEntry::Bytes(b) => (k, b),
            klonkt::archive_export::ExportEntry::Disk { path, .. } => (k, std::fs::read(path).unwrap()),
        })
        .collect();
    t.exec("DELETE FROM posts WHERE id = 'p'", []);
    std::fs::remove_dir_all(&root).unwrap();
    klonkt::archive_import::import_archive(&conn, &t.cfg, &files, "me", false, false).unwrap();

    assert_eq!(t.one::<String>("SELECT content FROM posts WHERE slug = 'film'", []), content);
    let mut back: Vec<String> = std::fs::read_dir(&root).unwrap().flatten().map(|f| std::fs::read_to_string(f.path()).unwrap()).collect();
    back.sort();
    assert_eq!(back, ["de film", "het beeld"]);
    assert!(!media.join("video").exists(), "niet in de openbare map");
}
