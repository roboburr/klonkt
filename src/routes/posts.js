import express from 'express';
import { Readable } from 'node:stream';
import { v4 as uuid } from 'uuid';
import path from 'path';
import fs from 'fs';
import multer from 'multer';
import ejs from 'ejs';
import db from '../config/database.js';
import { POST_TYPES, KEUZE_TYPES } from '../config/post-types.js';
import { requireAuth, requireSiteManager, isViewer } from '../middleware/auth.js';
import { dashboardTimeline } from '../services/ap-timeline.js';
import { createHash } from 'node:crypto';
import { dashboardRevision, dashboardRevisions, dashboardFeedTopic, liveEvents, liveEventSeq } from '../services/LiveState.js';
import { apEnabled, getSetting } from '../services/SettingsService.js';
import { pageLang, renderPage } from '../middleware/render.js';
import { t as i18nT } from '../services/i18n.js';
import { recordPageview, recordPostView } from '../services/StatsService.js';
import PermissionsService from '../services/PermissionsService.js';
import MarkdownService from '../services/MarkdownService.js';
import HtmlSanitizerService from '../services/HtmlSanitizerService.js';
import AudioEmbedService from '../services/AudioEmbedService.js';
import PlaylistService from '../services/PlaylistService.js';
import { audioEnabled } from '../config/features.js';
import { audioUrl } from '../services/AudioStreamService.js';
import { toWebp } from '../services/ImageWebpService.js';
import { stripUpload, STRIP_FAILED } from '../services/MediaPrivacy.js';
import VideoCoverService from '../services/VideoCoverService.js';
import ActivityPubService, { decideOwnerFollowRequest, listSentFollowRequests, resendFollowRequest, retractFollowRequest, threadKey } from '../services/ActivityPubService.js';
import ActivityLogService from '../services/ActivityLogService.js';
import { deletePost } from '../services/PostDeletion.js';
import { normalizeAccountHandle, safeUrl } from '../services/ap-core.js';
import * as Guardianship from '../services/guardianship/index.js';
import * as HubInvite from '../services/hub-invite.js';
import { hubNews, hubChannels, hubChannel, hubRecentPlays, invalidateHubRecentPlays, lookupHubChannel, lookupHubItem, hubPostItem, resolveHubTrack, resolveHubPlayRef, enrichTimelineImages, enrichTimelineAudio } from '../services/HubCatalog.js';
import { escapeHtml } from '../services/NoteRender.js';
import { safeFetch } from '../services/ap-transport.js';
import { premiumUnlocked } from '../services/PatreonService.js';
import { requiredCents as paidRequiredCents, patreonUrl as paidPatronUrl } from '../services/PaidPatreonService.js';
import { verifyBlob } from '../services/CryptoBox.js';
import { postEntry, listingRow, nietDirectSql } from '../services/PostAccessService.js';
import * as OWA from '../services/OpenWebAuthService.js';
import MusicMeta from '../services/MusicMeta.js';
import { mediaDir } from '../config/paths.js';
import { cirkelKandidaten, eigenTags, eigenTitel, kiesVerwant } from '../services/related-posts.js';
import { papActorSuspended } from '../services/PapAccounts.js';
import { formText } from '../services/FormInput.js';
import { renderVideos, waitsForVideo } from '../services/VideoStore.js';
import { offerSharing, sharingOn } from '../services/VideoSwarm.js';
import { sendRemoteVideo } from '../services/RemoteVideo.js';
import { dbDate, dbTime } from '../services/DbTime.js';

const POST_IMAGES_DIR = mediaDir('POST_IMAGES_PATH', 'post-images');
fs.mkdirSync(POST_IMAGES_DIR, { recursive: true });

const ALLOWED_IMAGE_EXT = new Set(['.jpg', '.jpeg', '.png', '.webp', '.gif']);
const MAX_IMAGE_BYTES = 10 * 1024 * 1024;

// Rich replies: media dropped/pasted into the reply editor. Images, audio and
// video, stored as-is (no transcode; a reply attachment is not a track).
const REPLY_MEDIA_DIR = mediaDir('REPLY_MEDIA_PATH', 'reply-media');
fs.mkdirSync(REPLY_MEDIA_DIR, { recursive: true });
const ALLOWED_REPLY_MEDIA_EXT = new Set([
  '.jpg', '.jpeg', '.png', '.webp', '.gif',
  '.mp3', '.m4a', '.ogg', '.opus', '.flac', '.wav',
  '.mp4', '.webm', '.mov',
]);
const MAX_REPLY_MEDIA_BYTES = 32 * 1024 * 1024;
const replyMediaUpload = multer({
  storage: multer.diskStorage({
    destination: (req, file, cb) => cb(null, REPLY_MEDIA_DIR),
    filename: (req, file, cb) => cb(null, `${uuid()}${path.extname(file.originalname).toLowerCase()}`),
  }),
  limits: { fileSize: MAX_REPLY_MEDIA_BYTES },
  fileFilter: (req, file, cb) => {
    const ext = path.extname(file.originalname).toLowerCase();
    if (!ALLOWED_REPLY_MEDIA_EXT.has(ext)) return cb(new Error('Media must be an image, audio or video file'));
    cb(null, true);
  },
});

const imageStorage = multer.diskStorage({
  destination: (req, file, cb) => cb(null, POST_IMAGES_DIR),
  filename: (req, file, cb) => {
    const ext = path.extname(file.originalname).toLowerCase();
    cb(null, `${uuid()}${ext}`);
  },
});
const imageUpload = multer({
  storage: imageStorage,
  limits: { fileSize: MAX_IMAGE_BYTES },
  fileFilter: (req, file, cb) => {
    const ext = path.extname(file.originalname).toLowerCase();
    if (!ALLOWED_IMAGE_EXT.has(ext)) {
      return cb(new Error('Image must be jpg/png/webp/gif'));
    }
    cb(null, true);
  },
});

// Generates a unique slug within the site: 'title', 'title-2', 'title-3', …
// A second post with the same title is NOT rejected ("already exists"),
// but automatically gets a free suffix. exceptId = the post being updated
// (allowed to keep its own slug).
function uniqueSlug(siteId, base, exceptId = null) {
  let candidate = base;
  let n = 2;
  for (;;) {
    const row = exceptId
      ? db.prepare('SELECT id FROM posts WHERE site_id = ? AND slug = ? AND id != ?').get(siteId, candidate, exceptId)
      : db.prepare('SELECT id FROM posts WHERE site_id = ? AND slug = ?').get(siteId, candidate);
    if (!row) return candidate;
    candidate = `${base}-${n++}`;
  }
}

const router = express.Router();

// Feed page size for "Load more" (Solo, News, Messages, Cirkel). 72 is divisible
// by 2/3/4 so every grid column count ends on a full row.
const FEED_PAGE = 72;

// ==================== UPLOAD IMAGE (cover or content) ====================
// Returns JSON {url} so the editor can stick it into the cover field or
// insert a markdown ![](url) into content.
router.post('/posts/upload-image', requireAuth, (req, res) => {
  imageUpload.single('image')(req, res, async (err) => {
    if (err) return res.status(400).json({ error: err.message });
    if (!req.file) return res.status(400).json({ error: 'No file' });
    // Wat er naast het beeld of geluid in zit -- de plek waar het gemaakt is --
    // gaat eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    if (!(await stripUpload(req.file))) return res.status(422).json({ error: STRIP_FAILED });
    const name = toWebp(req.file);
    const url = '/media/post-images/' + name;
    // An animated WebP cover → also make a muted loop MP4 (Safari plays it smoothly where the
    // animated WebP is janky on iOS). Best-effort; on failure we just return the still image.
    // The editor stores `video` in the hidden cover_video_url field for the cover.
    let video = null;
    try {
      const src = path.join(POST_IMAGES_DIR, name);
      if (VideoCoverService.isAnimatedWebp(src)) {
        const r = await VideoCoverService.animatedWebpToVideo(src, POST_IMAGES_DIR, path.basename(name, path.extname(name)) + '-v');
        if (r) video = '/media/post-images/' + path.basename(r.videoPath);
      }
    } catch { /* keep the still image */ }
    res.json({ url, video, size: req.file.size, mime: req.file.mimetype });
  });
});

// Rich replies: media for a reply (image/audio/video). Returns { url, mediaType, name }
// exactly as the editor's attachments JSON wants it; deliverReply re-validates.
router.post('/posts/upload-reply-media', requireSiteManager, (req, res) => {
  replyMediaUpload.single('media')(req, res, async (err) => {
    if (err) return res.status(400).json({ error: err.message });
    if (!req.file) return res.status(400).json({ error: 'No file' });
    const mime = String(req.file.mimetype || '');
    if (!/^(image|audio|video)\//.test(mime)) {
      try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
      return res.status(400).json({ error: 'Media must be an image, audio or video file' });
    }
    // Wat er naast het beeld of geluid in zit -- de plek waar het gemaakt is --
    // gaat eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    if (!(await stripUpload(req.file))) return res.status(422).json({ error: STRIP_FAILED });
    res.json({
      url: '/media/reply-media/' + req.file.filename,
      mediaType: mime,
      name: String(req.file.originalname || '').slice(0, 120),
    });
  });
});

const RESERVED_SLUGS = new Set([
  'auth', 'admin', 'login', 'register', 'logout',
  'archive', 'search', 'account', 'sites', 'comments',
  'posts', 'media', 'audio', 'forum',
  'tag', 'type', 'user', 'users', 'artiesten', 'leden', 'favorieten', 'feed.xml', 'atom.xml', 'sitemap.xml',
  'manifest.webmanifest', 'sw.js', 'favicon.ico', 'favicon.svg', 'assets',
  'authorize_interaction', 'fediverse', 'news', 'following', 'notifications', 'blocking', 'boosts',
  'paid', 'push', 'guardian',
  // De meeslepende leesweergave. Gereserveerd
  // omdat een bericht met deze slug de route anders zou overschaduwen.
  'read',
  // Het venster met alleen de speler.
  'player',
]);

/**
 * Parse the form's `pinned` field into a non-negative integer rank.
 * Empty / undefined / NaN / negative → 0 (= not pinned).
 * Otherwise: integer rank (1 = top of pinned stack, 2 = below, ...).
 *
 * Multiple posts CAN share the same rank — UI shows them tiebroken by
 * published_at DESC. Saying #2 twice doesn't error, it just duplicates.
 * (We don't enforce uniqueness at this layer because race conditions and
 * "swap two ranks" workflows are easier without a UNIQUE constraint.)
 */
function parsePinnedRank(raw) {
  const n = parseInt(raw, 10);
  if (!Number.isFinite(n) || n < 0) return 0;
  return n;
}

// Poll durations offered in the editor (seconds) — the Mastodon set (5m … 7d).
const POLL_DURATIONS = new Set([300, 1800, 3600, 21600, 43200, 86400, 259200, 604800]);
// Parse the editor's poll fields into the poll_json we store on the post (which
// buildNote federates as an AS2 Question). Returns null when no valid poll (< 2
// options or the poll checkbox is off). endTime is set from the chosen duration
// (default 1 day) so the Scheduler can close it.
function parsePollForm(body) {
  if (!body || !body.poll_enabled) return null;
  const raw = body.poll_option == null ? [] : (Array.isArray(body.poll_option) ? body.poll_option : [body.poll_option]);
  const options = [];
  const seen = new Set();
  for (const o of raw) {
    const name = String(o == null ? '' : o).trim().slice(0, 100);
    if (!name) continue;
    const key = name.toLowerCase();
    if (seen.has(key)) continue; seen.add(key);
    options.push({ name });
    if (options.length >= 8) break;
  }
  if (options.length < 2) return null;
  const dur = parseInt(body.poll_duration, 10);
  const secs = POLL_DURATIONS.has(dur) ? dur : 86400;
  return JSON.stringify({ multiple: !!body.poll_multiple, options, endTime: new Date(Date.now() + secs * 1000).toISOString(), closed: false });
}

// ==================== HOME (Posts list) ====================
router.get('/', (req, res) => {
  const site = res.locals.site;

  if (!site) {
    return renderPage(req, res, 'pages/welcome', {
      pageTitle: 'Welcome',
      bodyClass: 'on-special',
    });
  }

  // Wie kijkt er: een vriendenpost staat voor iedereen in de lijst, maar alleen
  // wie hem mag lezen krijgt hem met inhoud mee (listingRow, shaer-8zew). Een
  // post voor alleen de mensen erin staat er voor niemand in.
  const viewer = OWA.viewerFor(req, site, { unlockedSlug: null });

  // Pinned first — ordered by their rank (1 = top, 2 = below, etc).
  // pinned column is now an integer rank: 0 = not pinned, 1+ = pinned at
  // that position. Older boolean usage where pinned was always 1 still
  // works because integer ranks 1, 2, 3 sort the same as a flat 1.
  const pinnedPosts = db.prepare(`
    SELECT p.*, u.username as author_username
    FROM posts p JOIN users u ON p.author_id = u.id
    WHERE p.site_id = ? AND p.status = 'published' AND p.pinned > 0
      AND ${nietDirectSql('p.')}
    ORDER BY p.pinned ASC, p.published_at DESC
  `).all(site.id).map((p) => listingRow(p, viewer));

  // Regular posts: anything with pinned = 0. Paged in blocks of 72 (Load more).
  const append = req.query.append === '1';
  const offset = Math.max(0, parseInt(req.query.offset, 10) || 0);
  const rows = db.prepare(`
    SELECT p.*, u.username as author_username
    FROM posts p JOIN users u ON p.author_id = u.id
    WHERE p.site_id = ? AND p.status = 'published' AND p.pinned = 0
      AND ${nietDirectSql('p.')}
    ORDER BY p.published_at DESC
    LIMIT ? OFFSET ?
  `).all(site.id, FEED_PAGE + 1, offset).map((p) => listingRow(p, viewer));
  const hasMore = rows.length > FEED_PAGE;
  const posts = rows.slice(0, FEED_PAGE);
  const moreBase = res.locals.siteUrlBase || '';

  if (append) {
    return renderPage(req, res, 'partials/home-append', {
      posts, hasMore, nextOffset: offset + FEED_PAGE, moreBase,
      readerItems: readerItems(site, posts, req, viewer),
    });
  }

  recordPageview(site.id, req);

  // FEP-7628 slice 3: this account moved. A visitor who lands here deserves
  // the same signpost the fediverse gets — one big link to the new address.
  const movedTo = site.moved_to && /^https?:\/\//i.test(String(site.moved_to)) ? String(site.moved_to) : null;
  renderPage(req, res, 'pages/home', {
    pinnedPosts,
    posts,
    readerItems: readerItems(site, [...pinnedPosts, ...posts], req, viewer),
    hasMore, nextOffset: offset + FEED_PAGE, moreBase,
    movedTo,
    movedToLabel: movedTo ? (ActivityPubService.actorDisplay(site.slug, movedTo).handle || movedTo) : null,
    pageTitle: site.title,
    socialDescr: site.description || site.tagline || '',
    bodyClass: 'on-home',
    // mod/read.js: alleen nog de tik-op-een-bericht in de leesweergave.
    pageJs: 'read tape' + (sharingOn() ? ' video-share' : ''),
  });
});

// ==================== NEW POST FORM ====================
router.get('/posts/new', requireAuth, (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');
  if (!PermissionsService.canCreatePost(req.session.user, site)) {
    return res.status(403).send('No permission');
  }

  renderPage(req, res, 'pages/post-edit', {
    // post-edit neemt de playlist-editor op.
    pageJs: 'post-edit playlist-editor',
    post: {
      id: uuid(),
      title: '', slug: '', content: '', excerpt: '',
      status: 'draft', pinned: 0, tags: [],
      cover_image_url: '',
    },
    isNew: true,
    keuzeTypes: KEUZE_TYPES,
    pageTitle: 'New post',
    bodyClass: 'on-special',
  });
});

// ==================== CREATE POST ====================
// ── Per-post audio federation ──────────────────────────────────────────────
// "Share audio on the fediverse" is a per-post choice in the editor, but the underlying
// flag is per track (audio_tracks.fedi_open — it gates the file + drives the AS2 Audio
// attachment). NB: the file gate is per file, so opening a track in one post makes its file
// fetchable for every post that reuses it.
// ONE-WAY: opening is permanent. Once the file has federated it's out there — re-gating
// would be false security (remote copies keep the URL), so we never write fedi_open back to 0.
function setAudioFediOpen(siteId, content, open) {
  if (!open) return; // never close — see one-way note above
  const c = content || '';
  try {
    for (const m of c.matchAll(/\[\[track:([A-Za-z0-9_-]+)\]\]/g)) db.prepare('UPDATE audio_tracks SET fedi_open = 1 WHERE id = ? AND site_id = ?').run(m[1], siteId);
    for (const m of c.matchAll(/\[\[album:([^\]]+)\]\]/g)) db.prepare('UPDATE audio_tracks SET fedi_open = 1 WHERE site_id = ? AND album = ?').run(siteId, m[1].trim());
    // playlists.id is a GLOBAL key, so the site filter has to sit on the tracks: without it a
    // post on site A embedding site B's playlist would open B's files — permanently.
    for (const m of c.matchAll(/\[\[playlist:([A-Za-z0-9_-]+)\]\]/g)) db.prepare('UPDATE audio_tracks SET fedi_open = 1 WHERE site_id = ? AND id IN (SELECT track_id FROM playlist_tracks WHERE playlist_id = ?)').run(siteId, m[1]);
  } catch { /* non-fatal */ }
}
// True when the post references hosted audio AND all of it is currently fedi_open (drives the
// editor checkbox's initial state).
function postAudioFediOpen(siteId, content) {
  const c = content || '';
  if (!/\[\[(track|album|playlist):/i.test(c)) return false;
  let total = 0, open = 0;
  const tally = (r) => { if (r && r.media_id) { total++; if (r.fedi_open) open++; } };
  try {
    for (const m of c.matchAll(/\[\[track:([A-Za-z0-9_-]+)\]\]/g)) tally(db.prepare('SELECT fedi_open, media_id FROM audio_tracks WHERE id = ? AND site_id = ?').get(m[1], siteId));
    for (const m of c.matchAll(/\[\[album:([^\]]+)\]\]/g)) for (const r of db.prepare('SELECT fedi_open, media_id FROM audio_tracks WHERE site_id = ? AND album = ? AND media_id IS NOT NULL').all(siteId, m[1].trim())) tally(r);
    for (const m of c.matchAll(/\[\[playlist:([A-Za-z0-9_-]+)\]\]/g)) for (const r of db.prepare('SELECT t.fedi_open, t.media_id FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id WHERE pt.playlist_id = ? AND t.media_id IS NOT NULL').all(m[1])) tally(r);
  } catch { /* non-fatal */ }
  return total > 0 && open === total;
}

// Bake + cache a post's display HTML (ActivityPub `source` model): `content` stays the raw
// source (used by the editor + re-rendering), content_rendered holds the linkified render the
// page serves. Called after every create/edit. Non-fatal: the render route falls back to
// baking on the fly if this ever fails.
function cacheRenderedContent(postId, rawContent) {
  const raw = rawContent || '';
  // 1. Immediate + synchronous: bake #hashtags + URLs so the post renders enriched at once.
  try {
    db.prepare('UPDATE posts SET content_rendered = ? WHERE id = ?')
      .run(ActivityPubService.bakePostContent(raw), postId);
  } catch (e) { /* fallback bake in the render route keeps display correct */ }
  // 2. Async: resolve @mentions (webfinger, once) and re-store, WITHOUT blocking the save
  //    response — a moment later the post's @mentions are clickable too. A slow/dead remote
  //    server can't stall the save; on failure the sync bake from step 1 stands.
  ActivityPubService.bakePostContentWithMentions(raw)
    .then((html) => {
      try { db.prepare('UPDATE posts SET content_rendered = ? WHERE id = ?').run(html, postId); }
      catch (e) { /* keep the sync bake */ }
    })
    .catch(() => { /* keep the sync bake */ });
}

router.post('/posts/create', requireAuth, (req, res) => {
  const site = res.locals.site;
  if (!site || !PermissionsService.canCreatePost(req.session.user, site)) {
    return res.status(403).send('No permission');
  }
  // Verhuisd = niet meer schrijven. Dit moet HIER staan en niet pas bij
  // deliverCreate: die weigert alleen de bezorging, waarna de post gewoon in de
  // database belandt met een object-URI op een adres dat je hebt opgezegd. Dan
  // lijkt het gelukt, staat het er, en sterft het met het domein. Precies de
  // halve toestand die dit slot moet voorkomen.
  if (ActivityPubService.movedLock(site).locked) {
    return res.status(409).send('Dit account is verhuisd naar ' + ActivityPubService.movedLock(site).movedTo
      + '. Nieuwe berichten maak je daar. Wil je terug? Maak het verhuisadres leeg bij Uiterlijk.');
  }

  const { title, slug, content, excerpt, status, pinned, cover_image_url, tags, noindex, type } = req.body;
  const fanOnly = req.body.fan_only ? 1 : 0;
  const paid = (premiumUnlocked() && req.body.paid) ? 1 : 0;   // paid posts (klonkt-demo-aki)
  const paidEur = String(req.body.paid_min_eur || '').replace(',', '.').trim();
  const paidMinCents = paid && paidEur ? Math.round(parseFloat(paidEur) * 100) : null;
  const nsfw = req.body.nsfw ? 1 : 0;
  const cw = formText(req.body.content_warning).trim().slice(0, 200);
  const coverAlt = formText(req.body.cover_alt).trim().slice(0, 1500) || null; // cover alt text (a11y)
  const language = /^[a-z]{2,3}(-[A-Za-z]{2,4})?$/.test(req.body.language || '') ? req.body.language : (res.locals.lang || null); // BCP-47 content language

  // Content arrives as user-authored HTML from the WYSIWYG editor — sanitize
  // before storage. Shortcode text tokens like [[track:UUID]] live in text
  // nodes and pass through untouched.
  const cleanContent = HtmlSanitizerService.sanitize(content || '');

  // Generate slug from title if empty
  let finalSlug = (slug || title || '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');

  if (!finalSlug) return res.status(400).send('Title or slug required');
  if (RESERVED_SLUGS.has(finalSlug)) finalSlug = `${finalSlug}-post`;

  // Duplicate title/slug? Make it unique automatically (title-2, title-3, …) instead of rejecting.
  finalSlug = uniqueSlug(site.id, finalSlug);

  const finalType = POST_TYPES.has(type) ? type : 'post';
  const pollJson = parsePollForm(req.body);   // AS2 Question definition, or null
  const postId = uuid();
  const now = new Date().toISOString();
  let finalStatus = status || 'draft';
  let publishedAt = finalStatus === 'published' ? now : null;
  // Release planning: published + a future publish_at -> 'scheduled'
  // (the Scheduler makes it live at that moment). Past/empty -> live immediately.
  let publishAt = null;
  const pa = Date.parse(req.body.publish_at || '');
  if (req.body.schedule_enabled && finalStatus === 'published' && Number.isFinite(pa) && pa > Date.now()) {
    finalStatus = 'scheduled';
    publishAt = new Date(pa).toISOString();
    publishedAt = null;
  }
  // Een video die nog omgezet wordt: de post gaat vanzelf live als hij klaar is.
  if (finalStatus === 'published' && waitsForVideo(cleanContent)) {
    finalStatus = 'scheduled';
    publishAt = now;
    publishedAt = null;
  }

  db.prepare(`
    INSERT INTO posts (
      id, site_id, slug, author_id, title, content, excerpt,
      status, cover_image_url, cover_video_url, cover_alt, language, pinned, tags, type, noindex, fan_only, nsfw, content_warning, poll_json, publish_at,
      created_at, updated_at, published_at
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
  `).run(
    postId, site.id, finalSlug, req.session.user.id,
    title || finalSlug, cleanContent, excerpt || '',
    finalStatus, cover_image_url || null, (req.body.cover_video_url || null), coverAlt, language, parsePinnedRank(pinned),
    JSON.stringify((tags || '').split(',').map(t => t.trim()).filter(Boolean)),
    finalType, noindex ? 1 : 0, fanOnly, nsfw, cw, pollJson, publishAt,
    now, now, publishedAt
  );
  cacheRenderedContent(postId, cleanContent); // bake display HTML (ActivityPub `source` model)
  db.prepare('UPDATE posts SET paid = ?, paid_min_cents = ? WHERE id = ?').run(paid, paidMinCents, postId);

  // Per-post "share audio on the fediverse" → set fedi_open on this post's hosted tracks
  // BEFORE federating, so the Create note carries the right Audio attachments.
  setAudioFediOpen(site.id, cleanContent, req.body.fedi_open_audio);

  if (finalStatus === 'published') {
    try {
      db.prepare(
        'INSERT INTO posts_fts(content, title, author, post_id) VALUES (?, ?, ?, ?)'
      ).run(HtmlSanitizerService.toPlainText(cleanContent), title || '', req.session.user.username, postId);
    } catch (e) { /* FTS index issues are non-fatal */ }

    // ActivityPub: federate a freshly published post to followers. fan_only → delivered
    // to followers but addressed followers-only (option A: "fans" = your fedi followers).
    if (status === 'published') {
      ActivityPubService.deliverCreate(site, {
        id: postId, slug: finalSlug, title: title || finalSlug,
        content: cleanContent, cover_image_url: cover_image_url || null, cover_video_url: req.body.cover_video_url || null, cover_alt: coverAlt, language,
        published_at: publishedAt, created_at: now, fan_only: fanOnly, paid, paid_min_cents: paidMinCents, excerpt: excerpt || '', nsfw, content_warning: cw, poll_json: pollJson,
      }).catch(() => { /* best-effort */ });
    }
  }

  // HTMX request -> return redirect header
  if (req.headers['hx-request']) {
    res.setHeader('HX-Redirect', `${res.locals.siteUrlBase || ''}/${finalSlug}`);
    return res.send('OK');
  }

  res.redirect(`${res.locals.siteUrlBase || ''}/${finalSlug}`);
});

// ==================== EDIT POST FORM ====================
router.get('/posts/:slug/edit', requireAuth, (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');

  const post = db.prepare(
    'SELECT * FROM posts WHERE site_id = ? AND slug = ?'
  ).get(site.id, req.params.slug);

  if (!post) return res.status(404).send('Post not found');
  if (!PermissionsService.canEditPost(req.session.user, post, site)) {
    return res.status(403).send('No permission');
  }

  if (post.tags) {
    try { post.tags = JSON.parse(post.tags); } catch { post.tags = []; }
  } else {
    post.tags = [];
  }

  // A poll with votes is frozen (options can't change) — flag it so the editor disables the poll fields.
  let pollLocked = false;
  try { pollLocked = !!(post.poll_json && db.prepare('SELECT 1 FROM poll_votes WHERE post_id = ? LIMIT 1').get(post.id)); } catch { /* ignore */ }

  renderPage(req, res, 'pages/post-edit', {
    // Zelfde modules als de nieuw-route hierboven: zonder deze regel laadt de
    // editor niet, en dan wist een opslag de post (shaer-5s1, de beet van 7-8).
    pageJs: 'post-edit playlist-editor',
    post,
    isNew: false,
    keuzeTypes: KEUZE_TYPES,
    pollLocked,
    fediOpenAudio: postAudioFediOpen(site.id, post.content),
    pageTitle: 'Edit: ' + (post.title || 'Untitled'),
    bodyClass: 'on-special',
  });
});

// ==================== SAVE POST ====================
router.post('/posts/:slug/save', requireAuth, (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');

  const post = db.prepare(
    'SELECT * FROM posts WHERE site_id = ? AND slug = ?'
  ).get(site.id, req.params.slug);

  if (!post) return res.status(404).send('Post not found');
  if (!PermissionsService.canEditPost(req.session.user, post, site)) {
    return res.status(403).send('No permission');
  }

  // Verhuisd: een BESTAANDE post bewerken mag nog -- daar wil je juist "ik ben
  // verhuisd naar ..." in kunnen zetten, en die URI bestaat al. Een concept
  // alsnog publiceren mag niet: dat is nieuwe inhoud op een adres dat je hebt
  // opgezegd.
  if (post.status !== 'published' && String(req.body.status || '') === 'published'
      && ActivityPubService.movedLock(site).locked) {
    return res.status(409).send('Dit account is verhuisd. Publiceren doe je op '
      + ActivityPubService.movedLock(site).movedTo + '. Bestaande berichten bewerken kan hier wel.');
  }

  const { title, content, excerpt, status, pinned, cover_image_url, tags, noindex, type } = req.body;
  // Een direct bericht blijft voor de mensen erin: het vinkje 'alleen voor fans'
  // kan het niet breder maken (ap_visibility verandert hier niet mee).
  // Is de premium-laag dicht (de koppeling verviel), dan staan 'alleen voor fans',
  // 'betaald' en 'plannen' niet in het formulier. Wat er niet staat is dan niet
  // uitgezet: de post houdt wat hij had (shaer-1bdd).
  const premium = premiumUnlocked();
  const fanOnly = (premium ? req.body.fan_only : post.fan_only) || post.ap_visibility === 'direct' ? 1 : 0;
  const paid = (premium ? req.body.paid : post.paid) ? 1 : 0;   // paid posts (klonkt-demo-aki)
  const paidEur = String(req.body.paid_min_eur || '').replace(',', '.').trim();
  const paidMinCents = !premium ? post.paid_min_cents : paid && paidEur ? Math.round(parseFloat(paidEur) * 100) : null;
  const nsfw = req.body.nsfw ? 1 : 0;
  const cw = formText(req.body.content_warning).trim().slice(0, 200);
  const coverAlt = formText(req.body.cover_alt).trim().slice(0, 1500) || null; // cover alt text (a11y)
  const language = /^[a-z]{2,3}(-[A-Za-z]{2,4})?$/.test(req.body.language || '') ? req.body.language : (res.locals.lang || null); // BCP-47 content language
  const newSlug = req.body.slug;
  const action = req.body.action || 'save';
  const finalType = POST_TYPES.has(type) ? type : (post.type || 'post');

  // A poll that has already received votes is frozen (you can still edit the surrounding
  // post, but not the options) — changing options after votes would scramble the tally and
  // is disallowed on the fediverse too. Otherwise re-parse the poll form (add/remove/disable).
  const hasVotes = !!(post.poll_json && (() => { try { return db.prepare('SELECT 1 FROM poll_votes WHERE post_id = ? LIMIT 1').get(post.id); } catch { return false; } })());
  const pollJson = hasVotes ? post.poll_json : parsePollForm(req.body);

  // Sanitize before storage — same pipeline as create.
  const cleanContent = HtmlSanitizerService.sanitize(content || '');

  let finalSlug = post.slug;
  if (newSlug && newSlug !== post.slug) {
    const cleaned = newSlug.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
    const safe = RESERVED_SLUGS.has(cleaned) ? `${cleaned}-post` : cleaned;
    // Duplicate slug? Make it unique automatically instead of rejecting (own post may keep its slug).
    finalSlug = uniqueSlug(site.id, safe, post.id);
  }

  const now = new Date().toISOString();
  let finalStatus = status || post.status;
  let publishedAt = post.published_at;

  if (action === 'publish') {
    finalStatus = 'published';
    if (!publishedAt) publishedAt = now;
  }

  // Release planning: published + future publish_at -> 'scheduled'.
  let publishAt = null;
  const planned = premium ? req.body.schedule_enabled : post.status === 'scheduled';
  const pa = Date.parse((premium ? req.body.publish_at : post.publish_at) || '');
  if (planned && finalStatus === 'published' && Number.isFinite(pa) && pa > Date.now()) {
    finalStatus = 'scheduled';
    publishAt = new Date(pa).toISOString();
    publishedAt = null;
  }
  // Een nieuwe video in een post die al live is haalt hem niet offline: die
  // krijgt een Update als hij klaar is. Een andere post wacht erop.
  if (finalStatus === 'published' && post.status !== 'published' && waitsForVideo(cleanContent)) {
    finalStatus = 'scheduled';
    publishAt = now;
    publishedAt = post.published_at;
  }

  db.prepare(`
    UPDATE posts SET
      title = ?, content = ?, excerpt = ?, status = ?,
      cover_image_url = ?, cover_video_url = ?, cover_alt = ?, language = ?, pinned = ?, tags = ?,
      type = ?, noindex = ?, fan_only = ?, nsfw = ?, content_warning = ?, poll_json = ?, publish_at = ?,
      slug = ?, published_at = ?, updated_at = ?
    WHERE id = ?
  `).run(
    title, cleanContent, excerpt, finalStatus,
    cover_image_url || null, (req.body.cover_video_url || null), coverAlt, language, parsePinnedRank(pinned),
    JSON.stringify((tags || '').split(',').map(t => t.trim()).filter(Boolean)),
    finalType, noindex ? 1 : 0, fanOnly, nsfw, cw, pollJson, publishAt,
    finalSlug, publishedAt, now, post.id
  );
  cacheRenderedContent(post.id, cleanContent); // re-bake display HTML on edit (ActivityPub `source` model)
  db.prepare('UPDATE posts SET paid = ?, paid_min_cents = ? WHERE id = ?').run(paid, paidMinCents, post.id);

  // Per-post "share audio on the fediverse" → set fedi_open on this post's hosted tracks
  // BEFORE federating, so the Update/Create note carries the right Audio attachments.
  setAudioFediOpen(site.id, cleanContent, req.body.fedi_open_audio);

  // Update FTS
  try {
    db.prepare('DELETE FROM posts_fts WHERE post_id = ?').run(post.id);
    if (finalStatus === 'published') {
      db.prepare(
        'INSERT INTO posts_fts(content, title, author, post_id) VALUES (?, ?, ?, ?)'
      ).run(HtmlSanitizerService.toPlainText(cleanContent), title || '', req.session.user.username, post.id);
    }
  } catch (e) { /* FTS issues non-fatal */ }

  // ActivityPub: federate edits to followers. A post that BECOMES published →
  // Create (new post); an already-published post that's edited → Update (so
  // Mastodon refreshes its cached copy). fan_only → followers-only (option A).
  // Een post voor alleen de mensen erin gaat nooit naar de volgers, ook niet
  // als hij hier bewerkt wordt (shaer-ypug). De rij weet het; het object
  // hieronder droeg ap_visibility niet mee.
  if (finalStatus === 'published' && post.ap_visibility !== 'direct') {
    const apPost = db.prepare('SELECT * FROM posts WHERE id = ?').get(post.id) || {
      id: post.id, slug: finalSlug, title: title || finalSlug,
      content: cleanContent, cover_image_url: cover_image_url || null, cover_video_url: req.body.cover_video_url || null, cover_alt: coverAlt, language,
      published_at: publishedAt, created_at: post.created_at, fan_only: fanOnly, paid, paid_min_cents: paidMinCents, excerpt: excerpt || '', nsfw, content_warning: cw, poll_json: pollJson,
    };
    // Op een verhuisd account mag een BESTAANDE post nog bewerkt worden -- daar
    // wil je juist "ik ben verhuisd naar ..." in kunnen zetten, en die URI
    // bestaat al. Wat niet mag is een concept alsnog publiceren: dat is nieuwe
    // inhoud op een adres dat je hebt opgezegd. deliverCreate/deliverUpdate
    // weigeren zelf ook, dit voorkomt alleen de lokale halve toestand.
    if (post.status !== 'published') ActivityPubService.deliverCreate(site, apPost).catch(() => { /* best-effort */ });
    else ActivityPubService.deliverUpdate(site, apPost).catch(() => { /* best-effort */ });
  }

  // Pin/unpin/reorder → push Add/Remove activities so followers' instances update the
  // pinned order immediately (reliable, unlike re-fetching the cached featured collection).
  if ((post.pinned || 0) !== parsePinnedRank(pinned)) {
    const unpinned = (post.pinned || 0) > 0 && parsePinnedRank(pinned) === 0 ? [post.id] : [];
    ActivityPubService.resyncFeaturedPins(site, unpinned).catch(() => { /* best-effort */ });
  }

  res.redirect(`${res.locals.siteUrlBase || ''}/${finalSlug}`);
});

// ==================== DELETE POST ====================
router.post('/posts/:slug/delete', requireAuth, (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');

  const post = db.prepare(
    'SELECT * FROM posts WHERE site_id = ? AND slug = ?'
  ).get(site.id, req.params.slug);

  if (!post) return res.status(404).send('Not found');
  if (!PermissionsService.canDeletePost(req.session.user, post, site)) {
    return res.status(403).send('No permission');
  }

  // ActivityPub: tell followers the post is gone (Delete + Tombstone) if it was
  // federated (any published post now federates — fan_only goes followers-only).
  // Fire before the row is removed — we still have post.id (= the Note id).
  if (post.status === 'published') {
    ActivityPubService.deliverDelete(site, post).catch(() => { /* best-effort */ });
  }

  // Cascade: comments + FTS row, THEN the post itself.
  // FK constraints are ON (config/database.js), so a bare DELETE on posts
  // fails when comments still reference it.
  deletePost(post.id);

  if (req.headers['hx-request']) {
    res.setHeader('HX-Redirect', res.locals.siteUrlBase || '/');
    return res.send('OK');
  }
  res.redirect(res.locals.siteUrlBase || '/');
});

// ==================== ARCHIVE ====================
router.get('/archive', (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('No site');

  const posts = db.prepare(`
    SELECT p.*, u.username as author_username
    FROM posts p JOIN users u ON p.author_id = u.id
    WHERE p.site_id = ? AND p.status = 'published' AND ${nietDirectSql('p.')}
    ORDER BY p.published_at DESC
  `).all(site.id);

  // Group by year/month
  const grouped = {};
  for (const post of posts) {
    if (!post.published_at) continue;
    const d = dbDate(post.published_at);
    const year = d.getFullYear();
    const month = d.getMonth();
    const monthName = ['januari','februari','maart','april','mei','juni','juli','augustus','september','oktober','november','december'][month];

    if (!grouped[year]) grouped[year] = {};
    if (!grouped[year][monthName]) grouped[year][monthName] = [];
    grouped[year][monthName].push(post);
  }

  renderPage(req, res, 'pages/archive', {
    grouped,
    totalPosts: posts.length,
    pageTitle: 'Archive - ' + site.title,
    bodyClass: 'on-archive',
  });
});

// Local likes/favourites are removed — engagement is fediverse-only now
// (the ⭐ on a post likes via the fediverse). No post_likes, no /favorieten.

// Newer/Older neighbours across ALL posts in feed order. Shared by the full
// post render and the fan gate (premium fan_only) so navigation is consistent
// everywhere. Solo: within the site (pinned first, then date). Hub: globally by date.
// Renders a post's display HTML: baked content + the dynamic audio/embed layer.
// Extracted so the paid unlock (slice 4) serves the exact same body as the page.
// Dezelfde berichten, klaar voor de leesweergave.
//
// Tijdlijn en Grid tonen kaartjes; Lezen toont het hele stuk. Het is dus geen
// andere PAGINA maar een andere vorm van dezelfde rijen -- vandaar dat de feed
// ze alledrie meestuurt en CSS kiest, precies zoals timeline/grid dat al deden.
//
// Het lijf loopt door PostAccessService: een gesloten poort levert hier GEEN
// tekst op, want wat niet gerenderd wordt kan ook niet lekken.
function readerItems(site, rows, req, viewer = OWA.viewerFor(req, site, { unlockedSlug: null })) {
  return rows.map((post) => ({
    post,
    entry: postEntry(post, viewer, { renderBody: (p) => renderPostBodyHtml(site, p, req) }),
  }));
}

export function renderPostBodyHtml(site, post, req) {
  let html = (post.content_rendered != null && post.content_rendered !== '')
    ? post.content_rendered
    : ActivityPubService.bakePostContent(post.content || '');
  if (audioEnabled()) {
  if (site.enable_audio_player !== 0) {
    html = AudioEmbedService.autoembed(html);
    html = AudioEmbedService.embedMediaShortcodes(html);
    html = AudioEmbedService.embedExternalLinkShortcodes(html);

    // Fetch any tracks referenced by [[track:id]] in this post.
    // Cheap to do unconditionally — only matches if the post actually has shortcodes.
    const trackIds = [...html.matchAll(/\[\[track:([A-Za-z0-9_-]+)\]\]/g)].map(m => m[1]);
    if (trackIds.length) {
      const placeholders = trackIds.map(() => '?').join(',');
      const rows = db.prepare(`
        SELECT t.id, t.title, t.artist, t.cover_url, t.credit, t.license,
               t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
        FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
        WHERE t.site_id = ? AND t.id IN (${placeholders})
      `).all(site.id, ...trackIds);
      const byId = new Map(rows.map(r => [r.id, r]));
      html = AudioEmbedService.embedTrackShortcodes(html, (id) => {
        const r = byId.get(id);
        if (!r) return null;
        return {
          id: r.id,
          title: r.title,
          artist: r.artist,
          cover: r.cover_url,
          credit: r.credit || '',
          license: r.license || '',
          link_spotify: r.link_spotify || '',
          link_youtube: r.link_youtube || '',
          link_soundcloud: r.link_soundcloud || '',
          url: r.filename ? audioUrl(r.filename) : '',  // '' = link-only track
        };
      });
    }

    // Album shortcodes: [[album:Some Album Name]]
    const albumNames = [...html.matchAll(/\[\[album:([^\]]+)\]\]/g)].map(m => m[1].trim());
    if (albumNames.length) {
      const placeholders = albumNames.map(() => '?').join(',');
      const albumRows = db.prepare(`
        SELECT t.id, t.title, t.artist, t.album, t.cover_url, t.position,
               t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
        FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
        WHERE t.site_id = ? AND t.album IN (${placeholders})
        ORDER BY t.position ASC, t.created_at ASC
      `).all(site.id, ...albumNames);
      const byAlbum = new Map();
      for (const r of albumRows) {
        // Link-only tracks (no file) remain in the album overview (url '').
        if (!byAlbum.has(r.album)) byAlbum.set(r.album, []);
        byAlbum.get(r.album).push({
          id: r.id,
          url: r.filename ? audioUrl(r.filename) : '',
          title: r.title || 'Untitled',
          artist: r.artist || '',
          cover: r.cover_url || '',
          link_spotify: r.link_spotify || '',
          link_youtube: r.link_youtube || '',
          link_soundcloud: r.link_soundcloud || '',
        });
      }
      html = AudioEmbedService.embedAlbumShortcodes(html, (name) => {
        const tracks = byAlbum.get(name);
        if (!tracks || !tracks.length) return null;
        return {
          title: name,
          artist: tracks[0].artist || '',
          cover: tracks[0].cover || '',
          tracks,
        };
      });
    }

    // Playlist shortcodes: [[playlist:some-slug-id]] — first-class entity.
    // Editing the playlist propagates to every post that embeds it.
    const playlistIds = [...html.matchAll(/\[\[playlist:([a-z0-9][a-z0-9-]*)\]\]/gi)]
      .map(m => m[1].toLowerCase());
    if (playlistIds.length) {
      const isAdmin = req.session?.user?.role === 'god';
      html = AudioEmbedService.embedPlaylistShortcodes(html, (id) => {
        return PlaylistService.get(site.id, id, audioUrl);
      }, { isAdmin });
    }
  }
  } else {
    // LITE mode (KLONKT_AUDIO=off): no own audio (no ffmpeg/stream route).
    // External embeds (YouTube/SoundCloud/Spotify) remain; the own-audio
    // shortcodes ([[track]]/[[album]]/[[playlist]]) are cleanly stripped.
    html = AudioEmbedService.autoembed(html);
    html = AudioEmbedService.embedMediaShortcodes(html);
    html = AudioEmbedService.embedExternalLinkShortcodes(html);
    html = html.replace(/\[\[(track|album|playlist):[^\]]+\]\]/gi, '');
  }
  const lang = pageLang(req);
  return offerSharing(renderVideos(html, lang, post.status === 'scheduled'), lang);
}

// A short public teaser for a paid post: its excerpt, else the first ~280 chars
// of the (stripped) content. Shared by the web gate and federation.
function paidTeaser(post, max = 280) {
  if (post && post.excerpt && String(post.excerpt).trim()) return String(post.excerpt).trim();
  // Only the FIRST paragraph: a paid teaser must never spill later content.
  const html = String((post && post.content) || '');
  const firstP = (html.match(/<p[^>]*>([\s\S]*?)<\/p>/i) || [null, html])[1] || '';
  const text = firstP.replace(/<[^>]+>/g, ' ').replace(/&[a-z#0-9]+;/gi, ' ').replace(/\s+/g, ' ').trim();
  return text.length > max ? text.slice(0, max).replace(/\s+\S*$/, '') + '…' : text;
}

// De muziek van een betaalde post op de poortpagina zelf.
//
// WAAROM DIE DAAR HOORT. Zodra een nummer `fedi_open` is, federeert het als
// eigen Audio-object en speelt het bij iedereen die de post in een hub of in
// Mastodon tegenkomt. Toonde de poort het dan NIET, dan was de muziek overal
// beschikbaar behalve op de site die hem uitbrengt -- en dat is de verkeerde
// kant op (Robin, 24-8). De muur staat om de tekst.
//
// ALLES OF NIETS. Alleen als ELK nummer waar de post naar wijst open staat.
// Een shortcode rendert zijn hele lijst, dus bij een half-open bandje zou de
// speler ook de gesloten nummers krijgen -- en /audio/stream laat een
// gelijke-oorsprong-fetch door, dus dat is geen theoretisch lek maar een echt.
// Half open is hier dus dicht.
//
// De TEKST komt hier niet langs: we geven renderPostBodyHtml een post mee die
// alleen uit de audio-shortcodes bestaat. Wat niet meegegeven wordt kan ook
// niet lekken -- dezelfde regel als bij readerItems.
export function paidOpenAudioHtml(site, post, req) {
  if (!postAudioFediOpen(site.id, post.content)) return '';
  const codes = String(post.content || '').match(/\[\[(?:track|album|playlist):[^\]]+\]\]/gi) || [];
  if (!codes.length) return '';
  const alleenMuziek = codes.join('\n');
  try {
    return renderPostBodyHtml(site, { ...post, content: alleenMuziek, content_rendered: alleenMuziek }, req);
  } catch { return ''; /* geen speler is geen kapotte poort */ }
}

function postNeighbors(site, post) {
  const ordered = db.prepare(`
    SELECT id, slug, title, pinned FROM posts
    WHERE site_id = ? AND status = 'published' AND ${nietDirectSql()}
    ORDER BY (pinned = 0) ASC, pinned ASC, published_at DESC
  `).all(site.id);
  const idx = ordered.findIndex((p) => p.id === post.id);
  const newerPost = idx > 0 ? ordered[idx - 1] : null;
  const olderPost = (idx >= 0 && idx < ordered.length - 1) ? ordered[idx + 1] : null;
  if (newerPost) newerPost._urlBase = '';
  if (olderPost) olderPost._urlBase = '';
  return { newerPost, olderPost };
}

// ==================== REMOTE INTERACTION (reply to a fediverse post as your site) ====================
// Standard fediverse "reply from your own server" landing endpoint. A post page
// elsewhere bounces the visitor here with ?uri=<remote post>; the site owner
// composes a reply that federates back to that post.
router.get('/authorize_interaction', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const uri = (req.query.uri || '').toString();
  // Een andere Klonkt of de Hub geeft een nummer door om hier verder te spelen.
  // Dit adres kent elke fediverse-server; wie play= niet kent toont de post.
  if (uri && req.query.play !== undefined) {
    const { play, title = '', at = '' } = req.query;
    return res.redirect((res.locals.siteUrlBase || '') + '/player?' + new URLSearchParams({ uri, play, title, at }));
  }
  const replyOnly = req.query.dialog === '1' && req.get('HX-Request') === 'true';
  const sent = !!req.query.sent;
  const followed = !!req.query.followed;
  const voted = !!req.query.voted;
  const reported = !!req.query.reported;
  let target = null, followTarget = null;
  if (!sent && !followed && !voted && !reported && uri) {
    // Ondertekend als de site, net als de zoekbalk: een post die alleen voor
    // volgers zichtbaar is weigert een anonieme GET, en dan zegt deze pagina
    // "niet gevonden" over een post die de preview wel liet zien.
    try { target = await ActivityPubService.resolveRemoteNote(uri, site ? { asSlug: site.slug } : {}); } catch { /* ignore */ }
    // Not a post? Maybe the URI is a profile/actor → offer Follow, not reply.
    if (!target && !replyOnly) { try { followTarget = await ActivityPubService.resolveRemoteActor(uri, site ? { asSlug: site.slug } : {}); } catch { /* ignore */ } }
  }
  renderPage(req, res, 'pages/authorize-interaction', {
    pageJs: 'authorize-interaction reply-editor',
    pageTitleKey: 'fedi.remote_interact', // i18n: was hardcoded Dutch on non-NL sites
    bodyClass: 'on-special',
    uri,
    target,
    followTarget,
    sent,
    followed,
    voted: !!req.query.voted,
    reported: !!req.query.reported,
    liked: !!req.query.liked,
    boosted: !!req.query.boosted,
    reacted: (site && uri) ? ActivityPubService.getReaction(site.slug, uri) : { liked: false, boosted: false },
    siteTitle: site ? site.title : '',
    // De knoppen in de preview wijzen hierheen met ?reply=1 of ?report=1: dan
    // staat dat deel al open en hoef je niet twee keer te tikken.
    replyOnly,
    fragmentOnly: replyOnly,
    privatePage: replyOnly,
    replyOpen: replyOnly || !!req.query.reply,
    reportOpen: !!req.query.report,
  });
});

// ==================== DE SPELER IN EEN EIGEN VENSTER (shaer-fz0t) ====================
// Zonder uri neemt het venster over wat er in de andere vensters speelt; dat
// regelen de vensters zelf (player-windows.js) en mag elke bezoeker. Met een uri
// haalt de Klonkt van de beheerder een post van elders op en speelt hier verder:
//   /authorize_interaction?uri=<post>&play=<hoeveelste nummer>&title=<titel>&at=<seconde>
const askManager = (req, res, next) => (req.query.uri ? requireSiteManager(req, res, next) : next());
router.get('/player', askManager, async (req, res) => {
  const site = res.locals.site;
  const uri = String(req.query.uri || '').slice(0, 2048);
  let handover = null;
  let note = '';
  if (uri) {
    const queue = await handedQueue(site, uri, res);
    if (queue) handover = { ...queue, index: whichTrack(queue.tracks, req.query.title, req.query.play), at: secondsIn(req.query.at) };
    else note = playbackAllowedFor(site) ? 'player.nothing' : 'player.not_allowed';
  }
  renderPage(req, res, 'pages/player', {
    pageTitleKey: 'player.title', bodyClass: 'on-special on-player', privatePage: !!uri, handover, note, uri,
  });
});

// Je bent op bezoek bij een andere Klonkt en start daar muziek (shaer-z8fl.2). De kamer
// vraagt hier wat dat is. Wie het verzoek deed staat al vast: services/PlayerRooms.js laat
// alleen adressen van die site zelf door.
router.post('/player/from', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!playbackAllowedFor(site)) return res.status(403).json({ why: 'not_allowed' });
  const { uris, titles, title, index, at, add } = req.body || {};
  for (const uri of (Array.isArray(uris) ? uris : []).slice(0, 2)) {
    const queue = await handedQueue(site, String(uri).slice(0, 2048), res);
    if (!queue) continue;
    // Een post kan meer nummers hebben dan waar op geklikt is. Een bandje is een geheel.
    const wanted = new Set((Array.isArray(titles) ? titles : []).map((x) => clipMediaText(x, 80)));
    const tracks = queue.asTape ? queue.tracks : queue.tracks.filter((tr) => wanted.has(tr.title));
    // Een speler van elders (YouTube) heet hier anders dan daar.
    if (!tracks.length && (wanted.size > 1 || queue.tracks[0].embed)) tracks.push(...queue.tracks);
    if (!tracks.length) continue;      // staat niet in de fediverse-versie: dan niets, en geen ander nummer
    return res.json({ ...queue, tracks, index: add ? 0 : whichTrack(tracks, title, index), at: secondsIn(at) });
  }
  res.status(404).json({ why: 'nothing' });
});

const secondsIn = (at) => Math.min(Math.max(0, Number(at) || 0), 24 * 3600);

// De titel wijst het nummer aan: niet elk nummer van een post gaat de fediverse op, dus het
// hoeveelste kan hier een ander zijn.
function whichTrack(tracks, title, nth) {
  const name = clipMediaText(title, 80);
  const named = name ? tracks.findIndex((tr) => tr.title === name) : -1;
  return Math.max(0, named >= 0 ? named : tracks.findIndex((tr) => tr.index === Number(nth)));
}

/** De nummers van een post van elders, klaar voor de speler; null als er niets (toegestaan) is. */
async function handedQueue(site, uri, res) {
  const row = playbackAllowedFor(site) ? await handedOver(site, uri) : null;
  const base = res.locals.siteUrlBase || '';
  const { fediQueueJson } = fediMediaForRow(row, {
    allowed: true, moreBase: base, postUrl: base + '/authorize_interaction?uri=' + encodeURIComponent(uri), t: res.locals.t,
  });
  return fediQueueJson ? JSON.parse(fediQueueJson) : null;
}

// Posts die van elders zijn doorgegeven staan niet in de tijdlijn. Even onthouden,
// want het venster vraagt daarna elk nummer apart op (/news/media).
const handed = new Map();
async function handedOver(site, uri) {
  if (!site || !/^https?:\/\//i.test(uri)) return null;
  const key = site.slug + ' ' + uri;
  const known = handed.get(key);
  if (known && Date.now() - known.at < 60 * 60 * 1000) return known.row;
  const post = await ActivityPubService.resolveRemoteNote(uri, { asSlug: site.slug }).catch(() => null);
  if (!post) return null;
  const row = { id: post.object_uri, url: post.url, content: post.content, author_name: post.actor_name, media_json: post.media };
  if (handed.size >= 100) handed.delete(handed.keys().next().value);
  // Onder beide adressen: dat van de pagina en dat van de post zelf.
  for (const id of new Set([uri, row.id])) handed.set(site.slug + ' ' + id, { row, at: Date.now() });
  return row;
}

// 📊 Vote on a remote fediverse poll from the interact page (any poll by URL, not just
// followed ones). Casts the Mastodon-standard ballot straight to the poll's author.
router.post('/authorize_interaction/vote', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  let choice = req.body.choice;
  if (choice == null) choice = [];
  if (!Array.isArray(choice)) choice = [choice];
  if (site && uri && choice.length) { try { await ActivityPubService.voteOnRemotePoll(site, uri, choice.map(String)); } catch { /* ignore */ } }
  res.redirect('/authorize_interaction?voted=1&uri=' + encodeURIComponent(uri));
});

// 🚩 Report a remote post/account to its home instance (sends an AS2 Flag).
router.post('/authorize_interaction/report', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  const actorUri = (req.body.actor_uri || '').toString();
  const reason = (req.body.reason || '').toString();
  if (site && (uri || actorUri)) { try { await ActivityPubService.sendReport(site, { objectUri: uri, actorUri, reason }); } catch { /* ignore */ } }
  res.redirect('/authorize_interaction?reported=1&uri=' + encodeURIComponent(uri || actorUri));
});

// ⭐ Like / unlike a remote post from your own site (toggle on the interact page).
router.post('/authorize_interaction/like', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  let on = false;
  if (site && uri) {
    on = !ActivityPubService.getReaction(site.slug, uri).liked;
    ActivityPubService.resolveRemoteNote(uri)
      .then((note) => note && ActivityPubService.sendInteraction(site, on ? 'like' : 'unlike', note.object_uri || uri, note.actor_uri))
      .catch((e) => console.warn('[AP] remote like failed:', e.message));
    // Eén schrijfpad (shaer-9e9): tussentabel + afgeleide vlag.
    ActivityPubService.setReaction(site.slug, uri, 'like', on);
  }
  if (req.get('X-Requested-With') === 'fetch') return res.json({ ok: true, on });
  res.redirect('/authorize_interaction?uri=' + encodeURIComponent(uri));
});

// 🔁 Boost / unboost a remote post from your own site (toggle on the interact page).
// Also flags it for the Cirkel (markBoosted is a no-op if the post isn't in your timeline).
router.post('/authorize_interaction/boost', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  let on = false;
  if (site && uri) {
    on = !ActivityPubService.getReaction(site.slug, uri).boosted;
    ActivityPubService.resolveRemoteNote(uri)
      .then((note) => {
        if (!note) return;
        const id = note.object_uri || uri;
        return Promise.resolve(ActivityPubService.sendInteraction(site, on ? 'boost' : 'unboost', id, note.actor_uri))
          // De note gaat mee: een boost zet niet alleen een vlag maar trekt de
          // post je tijdlijn in, ook als je de auteur niet volgt, zodat hij in
          // de Cirkel verschijnt.
          .then(() => ActivityPubService.setReaction(site.slug, uri, 'boost', on, { flagUri: id, note: on ? note : null }));
      })
      .catch((e) => console.warn('[AP] remote boost failed:', e.message));
    // Meteen zetten, zodat de knop klopt voordat de resolve terug is. Via
    // setReaction en niet via setMyReaction: ook dit korte moment mag geen
    // halve schrijfactie zijn. De resolve hierboven werkt hem daarna bij met de
    // note, zodat de post ook in je tijdlijn belandt.
    ActivityPubService.setReaction(site.slug, uri, 'boost', on);
  }
  if (req.get('X-Requested-With') === 'fetch') return res.json({ ok: true, on });
  res.redirect('/authorize_interaction?uri=' + encodeURIComponent(uri));
});

// Follow a remote actor from your own site (when the target is a profile, not a post).
router.post('/authorize_interaction/follow', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  if (!site || !uri) return res.redirect('/authorize_interaction?followed=1&uri=' + encodeURIComponent(uri));
  // Afwachten in plaats van wegsturen: ligt het verzoek bij de guardians, dan
  // moet dat op het scherm staan (shaer-p729). "followed=1" terwijl er niets
  // gebeurd is, is precies de leugen die de poort waardeloos maakt.
  ActivityPubService.followActor(site, uri)
    .then((r) => res.redirect('/authorize_interaction?' + (r && r.held ? 'held=1' : 'followed=1') + '&uri=' + encodeURIComponent(uri)))
    .catch((e) => {
      console.warn('[AP] remote follow failed:', e.message);
      res.redirect('/authorize_interaction?error=1&uri=' + encodeURIComponent(uri));
    });
});

router.post('/authorize_interaction', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const uri = (req.body.uri || '').toString();
  const text = (req.body.text || '').toString();
  const html = (req.body.content || '').toString();      // rich reply editor HTML (sanitized in deliverReply)
  const language = (req.body.language || '').toString();
  let attachments = [];
  try { attachments = JSON.parse(req.body.attachments || '[]'); } catch { /* geen media */ }
  let mentions;   // undefined = geen balk meegestuurd (legacy addressing)
  try { if (req.body.mentions !== undefined) mentions = JSON.parse(req.body.mentions || '[]'); } catch { mentions = undefined; }
  const viaFetch = req.get('X-Requested-With') === 'fetch';
  const replyOptions = { text, html, language, attachments, mentions };
  const hasContent = text.trim() || html.trim() || (Array.isArray(attachments) && attachments.length);
  const send = async (onStored) => {
    const parent = await ActivityPubService.resolveRemoteNote(uri, { asSlug: site.slug });
    return parent && ActivityPubService.deliverReply(site, {
      postId: parent.localPostId || '', postSlug: null, parent, ...replyOptions, onStored,
    });
  };
  if (viaFetch) {
    if (!site || !uri || !hasContent) return res.status(400).json({ ok: false });
    try {
      const reply = await send(() => res.json({ ok: true }));
      if (res.headersSent) return;
      if (reply?.id) return res.json({ ok: true });
    } catch (e) {
      console.warn('[AP] remote reply failed:', e.message);
      if (res.headersSent) return;
    }
    return res.status(422).json({ ok: false });
  }
  if (site && uri && hasContent) send().catch((e) => console.warn('[AP] remote reply failed:', e.message));
  res.redirect('/authorize_interaction?sent=1&uri=' + encodeURIComponent(uri));
});

// Manage / delete your own outbound fediverse replies (site owner only).
// Messages = Reacties + Meldingen in ONE inbox (your sent replies join the stream).
// The old /fediverse (manage) and /notifications pages redirect here.
// Hoeveel van de nieuwste berichten een gesprek op het dashboard laat zien
// (uit de Rust-branch, b23a3b4d). Lange gesprekken waren het zwaarste deel van
// /news/preview: op dev twee gesprekken van 75 en 40 berichten, samen 335 KB
// HTML, ook dichtgeklapt. De oudere komen bovenaan het gesprek met "Meer
// laden" (GET /messages?dashboard=1&thread=).
const DASHBOARD_THREAD_TAIL = 12;

// Alle waarden van een herhaalde queryparameter (?full=a&full=b). De sleutel
// van een gesprek kan een komma bevatten; qs splitst daar niet op.
function queryValues(value) {
  return [].concat(value ?? []).filter(v => typeof v === 'string' && v);
}

// Platte tekst van een bericht, alleen voor het zoekveld van Berichten.
function searchText(html) {
  return String(html || '').replace(/<[^>]*>/g, ' ')
    .replace(/&nbsp;/g, ' ').replace(/&lt;/g, '<').replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&')
    .split(/\s+/).filter(Boolean).join(' ');
}

// Laat van elk lang gesprek alleen de nieuwste berichten staan (dashboard).
// Het nieuwste ontvangen bericht blijft altijd: daar richt het antwoordveld
// zich op (messages.js, conversationTarget). Ongelezen berichten ook. De tekst
// van wat wegvalt gaat mee als olderText, zodat zoeken het gesprek nog vindt.
// Gesprekken in `full` zijn al helemaal geopend en blijven heel.
function shortenThreads(items, full, seenAt) {
  const sent = m => m.type === 'sent';
  for (const thread of items) {
    if (thread.type !== 'thread' || !Array.isArray(thread.messages)) continue;
    if (full.has(thread.key)) { thread.threadFull = true; continue; }
    const msgs = thread.messages;
    if (msgs.length <= DASHBOARD_THREAD_TAIL) continue;
    let start = msgs.length - DASHBOARD_THREAD_TAIL;
    const lastReceived = msgs.findLastIndex(m => !sent(m));
    if (lastReceived > -1) start = Math.min(start, lastReceived);
    const firstUnread = msgs.findIndex(m => !sent(m) && !m.readInThread && (dbTime(m.created_at) || 0) > seenAt);
    if (firstUnread > -1) start = Math.min(start, firstUnread);
    if (start === 0) continue;
    thread.olderText = msgs.splice(0, start)
      .map(m => `${m.name || m.handle || ''} ${searchText(m.content)}`).join(' ');
    thread.olderCount = start;
  }
}

// `dashboardFull`: undefined op de gewone Berichten-pagina (alles), een Set op
// het dashboard, met de gesprekken die daar al helemaal open staan.
function inboxPageData(site, offset, limit = FEED_PAGE, dashboardFull) {
  const page = gateEmbeds(site, site ? ActivityPubService.getMessages(site.slug, limit + 1, offset) : []);
  const items = page.slice(0, limit);
  const profiles = new Map(site ? ActivityPubService.listConnections(site.slug).map(person => [person.actor_uri, person]) : []);
  for (const thread of items) {
    if (thread.type !== 'thread' || thread.people.length > 1) continue;
    const cached = profiles.get(thread.replyTo.actorUri);
    if (!cached) continue;
    const person = thread.people[0] || {};
    if (person.icon && person.handle) continue;
    thread.contact = {
      name: person.name || cached.name,
      handle: person.handle || cached.handle,
      icon: person.icon || cached.icon,
    };
  }
  const seenAt = site ? ActivityPubService.notificationsSeenAt(site.slug) : 0;
  if (dashboardFull) shortenThreads(items, dashboardFull, seenAt);
  return { items, hasMore: page.length > limit, nextOffset: offset + limit, seenAt };
}

function pendingGuardianOffers(site) {
  if (!site) return [];
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const me = ActivityPubService.actorId(base, site.slug);
  return Guardianship.offersCollection(`${me}/queues/offers`, site.slug, me).orderedItems
    .filter(o => o['shaer:ward'] === me && o['shaer:needsMyAccept']);
}

router.get('/messages', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const offset = Math.max(0, parseInt(req.query.offset, 10) || 0);
  const dashboard = req.query.dashboard === '1';
  const moreBase = res.locals.siteUrlBase || '';
  // "Meer laden" bovenaan een ingekort gesprek op het dashboard: dat ene
  // gesprek helemaal. Hetzelfde venster als de kolom zelf (messageCount),
  // zodat de volgende verversing hetzelfde gesprek laat zien.
  const thread = dashboard ? queryValues(req.query.thread)[0] : null;
  if (thread) {
    const count = Number(req.query.messageCount);
    const limit = Number.isSafeInteger(count) ? Math.min(1000, Math.max(FEED_PAGE, count)) : FEED_PAGE;
    const whole = inboxPageData(site, 0, limit, new Set([thread]));
    const items = whole.items.filter(n => n.key === thread);
    if (!items.length) return res.status(404).type('text/plain').send('Not Found');
    // fragmentOnly: geen live-markering, de shell zet de pagina niet opnieuw op.
    return renderPage(req, res, 'partials/msg-thread-full', {
      items, seen: whole.seenAt, dashboard: true, privatePage: true, fragmentOnly: true, mayReply: res.locals.mayReply,
    });
  }
  const inbox = inboxPageData(site, offset, FEED_PAGE, dashboard ? new Set() : undefined);
  if (req.query.append === '1') {
    return renderPage(req, res, 'partials/messages-append', {
      ...inbox, seen: inbox.seenAt, moreBase, dashboard,
      privatePage: true, mayReply: res.locals.mayReply,
    });
  }
  if (site && !isViewer(req.session.user) && req.query.success !== 'reply_sent') ActivityPubService.markNotificationsSeen(site.slug);
  renderPage(req, res, 'pages/messages', {
    pageTitleKey: 'msg.title', bodyClass: 'on-special', pageJs: 'messages reply-editor',
    ...inbox, moreBase, guardianOffers: pendingGuardianOffers(site),
    openThread: req.query.openThread, success: req.query.success || null, error: req.query.error || null,
  });
});

function messageReturn(req, res) {
  return (res.locals.siteUrlBase || '') + (req.query.dashboard === '1' ? '/news/preview' : '/messages');
}

function messageUpdate(site, id) {
  const row = id && ActivityPubService.getSentRow(id);
  const sent = row?.site_slug === site.slug ? row : null;
  return {
    ok: true, revision: dashboardRevision(db, site.slug, 'messages'),
    thread: sent && threadKey({ ...sent, type: 'sent' }), messageId: sent?.id || null,
  };
}

function contactHandle(person) {
  const handle = person.handle || ActivityPubService.deriveHandle(person.actor_uri);
  return '@' + handle.replace(/^@/, '');
}

async function messageRecipient(site, input, selectedActor) {
  if (!input || input.length > 320) return null;
  const key = input.replace(/^@/, '').toLowerCase();
  const matches = ActivityPubService.listConnections(site.slug).filter(person =>
    contactHandle(person).slice(1).toLowerCase() === key &&
    (!selectedActor || person.actor_uri === selectedActor));
  if (matches.length === 1) return { uri: matches[0].actor_uri, handle: contactHandle(matches[0]) };
  if (selectedActor || matches.length > 1) return null;
  const handle = normalizeAccountHandle(input);
  const uri = handle && await ActivityPubService.webfingerResolve(handle);
  return uri && { uri, handle };
}

router.post('/messages/read', requireSiteManager, (req, res) => {
  if (res.locals.site) ActivityPubService.markNotificationsSeen(res.locals.site.slug);
  res.redirect(messageReturn(req, res) + '#berichten');
});

// The kid answers a guardianship offer from Berichten: the same C2S
// Accept/Reject pipeline the Shaer apps use (one path, one behavior).
router.post('/messages/guardianship', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const back = messageReturn(req, res);
  const answer = req.body.answer === 'accept' ? 'Accept' : (req.body.answer === 'reject' ? 'Reject' : null);
  const offer = String(req.body.offer || '').trim();
  if (!site || !answer || !offer) return res.redirect(back + '?error=guardianship');
  try {
    // Same C2S Accept/Reject the apps use; the handshake module records the
    // ward's accept and (once the candidate returns the handle) commits.
    const r = await ActivityPubService.ingestOutboxActivity(site, req.session.user, { type: answer, object: offer });
    if (r && r.status < 400) return res.redirect(back + '?success=' + (answer === 'Accept' ? 'guardian_accepted' : 'guardian_rejected'));
  } catch { /* fall through */ }
  res.redirect(back + '?error=guardianship');
});
// A ward answers a guardian's wave without publishing: a canned private note
// back to the sender (FEP-633c §5, shaer:wave reply). Same direct-note leg.
router.post('/messages/quick-reply', requireSiteManager, express.urlencoded({ extended: false }), async (req, res) => {
  const site = res.locals.site;
  const back = messageReturn(req, res);
  const to = String(req.body.to || '').trim();
  const text = String(req.body.text || '').trim().slice(0, 200);
  // Het dashboard ververst alleen Berichten. Een gewone formulierpost opent
  // het gesprek met de opgeslagen zwaai.
  const viaFetch = req.get('X-Requested-With') === 'fetch';
  const mis = (reden) => (viaFetch ? res.status(400).json({ ok: false, error: reden }) : res.redirect(back + '?error=' + reden));
  if (!site || !/^https?:\/\//i.test(to) || !text) return mis('quickreply');
  try {
    const toHandle = ActivityPubService.actorDisplay(site.slug, to).handle;
    const r = await ActivityPubService.deliverDirectNote(site, { recipients: [to], toHandle, text, wave: true });
    if (r) {
      const dashboard = req.query.dashboard === '1';
      const sent = ActivityPubService.getSentRow(r.id);
      const thread = sent && threadKey({ ...sent, type: 'sent' });
      if (viaFetch && dashboard) return res.json(messageUpdate(site, r.id));
      const location = back + (thread ? '?openThread=' + encodeURIComponent(thread) : '') + (dashboard ? '#berichten' : '');
      return viaFetch ? res.json({ ok: true, location }) : res.redirect(location);
    }
  } catch { /* fall through */ }
  return mis('quickreply');
});

// Een gekozen bericht wordt opnieuw opgezocht binnen de beheerde site.
// Alleen de opgeslagen ouder en ontvangers bepalen waar het antwoord heen gaat.
function messageReplyTarget(site, type, id) {
  const postById = (postId) => db.prepare('SELECT id, slug, fan_only, ap_visibility FROM posts WHERE site_id = ? AND id = ?').get(site.id, postId);
  if (type === 'mention') {
    const note = db.prepare('SELECT id, actor_uri, actor_handle, object_uri, created_at FROM ap_mentions WHERE slug = ? AND object_uri = ?').get(site.slug, id);
    if (!note) return null;
    const readThrough = { type, mentionId: note.id, handle: note.actor_handle, actorUri: note.actor_uri, created_at: note.created_at };
    return { recipients: [note.actor_uri], inReplyTo: note.object_uri, toHandle: note.actor_handle, readThrough };
  }
  if (type === 'reply') {
    const parent = ActivityPubService.getInteractionById(id);
    if (parent?.kind !== 'reply' || !parent.object_uri) return null;
    const post = postById(parent.post_id);
    if (!post) return null;
    const readThrough = { type, interactionId: parent.id, post_slug: post.slug, created_at: parent.created_at };
    if (['followers', 'direct', 'onbekend'].includes(parent.visibility) || post.ap_visibility === 'direct') {
      return { recipients: [parent.actor_uri], inReplyTo: parent.object_uri, post, readThrough };
    }
    return { parent, postId: post.id, postSlug: post.slug, visibility: ActivityPubService.noteAudience(post) === 'followers' ? 'friends' : undefined, readThrough };
  }
  if (type === 'sent') {
    const row = ActivityPubService.getSentRow(id);
    if (row?.site_slug !== site.slug) return null;
    const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
    const inReplyTo = ActivityPubService.noteId(base, row.id);
    const post = row.post_id ? postById(row.post_id) : null;
    const readThrough = { ...row, type };
    if (row.visibility === 'direct' || post?.ap_visibility === 'direct') {
      let recipients;
      try { recipients = JSON.parse(row.to_actors); } catch { /* oud bericht met één ontvanger */ }
      if (!Array.isArray(recipients) || !recipients.length) recipients = [row.to_actor];
      return { recipients, inReplyTo, post, toHandle: recipients[0] === row.to_actor ? row.to_handle : undefined, readThrough };
    }
    return {
      postId: post?.id || '', postSlug: post?.slug,
      parent: { object_uri: inReplyTo, actor_uri: row.to_actor, actor_handle: row.to_handle },
      visibility: row.visibility === 'friends' || ActivityPubService.noteAudience(post) === 'followers' ? 'friends' : undefined,
      readThrough,
    };
  }
  return null;
}

// De antwoordpijl stuurt het gekozen bericht mee. Het oudere draadformulier
// levert de interactie van het nieuwste antwoord of de tegenpartij aan.
// Beide gebruiken de rijke HTML uit de editor of het platte tekstveld.
router.post('/messages/reply', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const back = messageReturn(req, res);
  if (!site) return res.status(404).send('Site required');
  const type = String(req.body.message_type || '');
  const id = String(req.body.message_id || '');
  const addressed = type || id;
  const compose = req.body.recipient !== undefined;
  const json = (addressed || compose) && req.get('X-Requested-With') === 'fetch';
  const dashboard = req.query.dashboard === '1';
  const fail = (error) => {
    if (res.headersSent) return;
    return json ? res.status(400).json({ ok: false, error }) : res.redirect(back + '?error=' + error);
  };
  let savedId;
  let readThrough;
  const finish = (id) => {
    if (res.headersSent) return;
    if (readThrough) ActivityPubService.markMessageThreadRead(site.slug, readThrough);
    if (json) return res.json(dashboard ? messageUpdate(site, id) : { ok: true });
    // Ook op de losse pagina blijft het gesprek open na een antwoord, met je
    // eigen bericht onderaan in beeld (Robin, 9-12-2026). Net als na een zwaai.
    const params = new URLSearchParams({ success: 'reply_sent' });
    const { thread } = messageUpdate(site, id);
    if (thread) params.set('openThread', thread);
    return res.redirect(back + '?' + params + (dashboard ? '#berichten' : ''));
  };
  // De afzender kan het opgeslagen antwoord lezen terwijl federatie doorloopt.
  const onStored = json && dashboard ? finish : undefined;
  const text = String(req.body.text || '');
  const html = String(req.body.content || '');
  let attachments = [];
  try { attachments = JSON.parse(req.body.attachments || '[]'); } catch { /* geen media */ }
  let mentions;
  try { if (req.body.mentions !== undefined) mentions = JSON.parse(req.body.mentions || '[]'); } catch { mentions = undefined; }
  const language = String(req.body.language || '');
  // Leeg is leeg: een bericht zonder tekst EN zonder media is geen bericht.
  if (!text.trim() && !html.trim() && !(Array.isArray(attachments) && attachments.length)) return fail('reply_empty');

  const interactionId = parseInt(req.body.interaction_id, 10) || 0;
  const postSlug = String(req.body.post_slug || '');
  const toActor = String(req.body.to || '');
  try {
    if ((addressed || compose) && ActivityPubService.movedLock(site).locked) return fail('reply_failed');
    if (addressed) {
      const selected = messageReplyTarget(site, type, id);
      if (!selected) return fail('reply_target');
      const { readThrough: parentMessage, ...target } = selected;
      readThrough = parentMessage;
      const content = { text, html, attachments, language, onStored };
      const reply = target.parent
        ? await ActivityPubService.deliverReply(site, { ...target, ...content })
        : await Guardianship.deliverDirectNote(site, { ...target, ...content });
      if (!reply || reply.error) return fail('reply_failed');
      savedId = reply.id;
    } else if (compose) {
      const recipient = await messageRecipient(site, String(req.body.recipient || '').trim(), toActor);
      if (!recipient || ActivityPubService.isBlockedAny(recipient.uri)) return fail('reply_target');
      const reply = await Guardianship.deliverDirectNote(site, {
        recipients: [recipient.uri], toHandle: recipient.handle, text, html, language, attachments, onStored,
      });
      if (!reply) return fail('reply_failed');
      savedId = reply.id;
    } else if (interactionId && postSlug) {
      const post = db.prepare('SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?').get(site.id, postSlug);
      const parent = ActivityPubService.getInteractionById(interactionId);
      // De parent MOET bij deze post horen: anders zou een gemanipuleerd
      // formulier een antwoord onder andermans draad kunnen hangen.
      if (!post || !parent || parent.post_id !== post.id) return fail('reply_target');
      const reply = await ActivityPubService.deliverReply(site, {
        postId: post.id, postSlug: post.slug, parent, text, html, attachments, mentions, language,
      });
      if (!reply || reply.error) return fail('reply_failed');
      readThrough = { type: parent.kind, interactionId: parent.id, post_slug: post.slug, created_at: parent.created_at };
      savedId = reply.id;
    } else if (/^https?:\/\//i.test(toActor)) {
      const r = await Guardianship.deliverDirectNote(site, { recipients: [toActor], text, html, language, attachments });
      if (!r) return fail('reply_failed');
      savedId = r.id;
    } else {
      return fail('reply_target');
    }
  } catch (e) {
    console.warn('[AP] reply from Berichten failed:', e.message);
    return fail('reply_failed');
  }
  return finish(savedId);
});

router.get('/fediverse', requireSiteManager, (req, res) => res.redirect(`${res.locals.siteUrlBase || ''}/messages`));

router.post('/fediverse/:id/delete', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (site) {
    try { await ActivityPubService.deliverOutboxDelete(site, req.params.id); }
    catch (e) { console.warn('[AP] outbox delete failed:', e.message); }
  }
  res.redirect(req.query.dashboard === '1' ? messageReturn(req, res) + '#berichten' : (req.get('Referer') || `${res.locals.siteUrlBase || ''}/fediverse`));
});

// Moderation: remove an INCOMING reply from your thread (owner only). Tombstones the
// object URI so re-delivery and thread-crawling never bring it back. Works for private
// notes too (acts on the local copy; no remote fetch involved).
router.post('/interactions/:id/remove', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (site) {
    const r = ActivityPubService.rejectInteraction(site, parseInt(req.params.id, 10) || 0, 'removed by site owner');
    if (r.error) console.warn('[AP] interaction remove failed:', r.error);
  }
  res.redirect(req.get('Referer') || `${res.locals.siteUrlBase || ''}/`);
});

// Moderation: report an INCOMING reply to its home instance (owner only). Uses the
// locally stored object/actor URIs, so it also works for private notes that
// authorize_interaction cannot fetch (401/404).
router.post('/interactions/:id/report', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (site) {
    const tgt = ActivityPubService.interactionReportTarget(site, parseInt(req.params.id, 10) || 0);
    if (tgt && (tgt.objectUri || tgt.actorUri)) {
      try {
        const r = await ActivityPubService.sendReport(site, { objectUri: tgt.objectUri, actorUri: tgt.actorUri, reason: (req.body.reason || '').toString().slice(0, 500) });
        if (r && r.error) console.warn('[AP] interaction report failed:', r.error);
      } catch (e) { console.warn('[AP] interaction report failed:', e.message); }
    }
  }
  res.redirect(req.get('Referer') || `${res.locals.siteUrlBase || ''}/`);
});

// Edit one of your own outbound fediverse replies (owner only) → sends an Update(Note).
router.post('/fediverse/:id/edit', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const text = String(req.body.text || '');
  const html = String(req.body.content || '');   // rich reply editor HTML (sanitized in deliverOutboxUpdate)
  let mentions;   // undefined = geen balk meegestuurd: de genoemden blijven (shaer-4mo)
  try { if (req.body.mentions !== undefined) mentions = JSON.parse(req.body.mentions || '[]'); } catch { mentions = undefined; }
  let saved = false;
  if (site && (text.trim() || html.trim())) {
    try {
      const update = await ActivityPubService.deliverOutboxUpdate(site, req.params.id, text, {
        html, language: String(req.body.language || ''), mentions,
      });
      saved = !!update?.ok;
    } catch (e) { console.warn('[AP] outbox edit failed:', e.message); }
  }
  if (req.get('X-Requested-With') === 'fetch') {
    return res.status(saved ? 200 : 400).json(saved && req.query.dashboard === '1'
      ? messageUpdate(site) : { ok: saved });
  }
  res.redirect(req.query.dashboard === '1' ? messageReturn(req, res) + '#berichten' : (req.get('Referer') || `${res.locals.siteUrlBase || ''}/fediverse`));
});

// ==================== FEDIVERSE CLIENT: home timeline + following ====================
// Build a direct embed iframe for the first embeddable link (YouTube/Spotify/
// SoundCloud/Vimeo) in a remote post's content, so others' media plays inline.
function timelineEmbedHtml(html) {
  if (!html) return null;
  const re = /href=["']([^"']+)["']/gi; let m; const seen = new Set();
  while ((m = re.exec(html))) {
    const u = m[1]; if (seen.has(u)) continue; seen.add(u);
    let p; try { p = AudioEmbedService.detectProvider(u); } catch { p = null; }
    if (!p) {
      // PeerTube is decentralised (any instance), so it's not in detectProvider — match its watch URL
      // (/w/<id> or /videos/watch/<id>) and embed the player. Host is validated (safe chars only), so
      // it's safe to inline into the iframe src; a non-PeerTube /w/ URL just yields an empty iframe.
      const pt = u.match(/^https?:\/\/([\w.-]+(?::\d+)?)\/(?:w|videos\/watch)\/([\w-]{6,})/i);
      if (pt) return `<iframe class="tl-embed-frame" src="https://${pt[1]}/videos/embed/${pt[2]}" title="PeerTube" loading="lazy" frameborder="0" allow="autoplay; fullscreen; picture-in-picture" allowfullscreen></iframe>`;
      continue;
    }
    if (p.provider === 'youtube') return `<iframe class="tl-embed-frame" src="https://www.youtube-nocookie.com/embed/${p.id}" title="YouTube" loading="lazy" frameborder="0" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture" allowfullscreen></iframe>`;
    if (p.provider === 'spotify') return `<iframe class="tl-embed-frame tl-embed-spotify" src="https://open.spotify.com/embed/${p.type}/${p.id}" title="Spotify" loading="lazy" frameborder="0" allow="encrypted-media"></iframe>`;
    if (p.provider === 'soundcloud') return `<iframe class="tl-embed-frame tl-embed-sc" src="https://w.soundcloud.com/player/?url=${encodeURIComponent(p.url)}&color=%23ff5500&visual=false" title="SoundCloud" loading="lazy" frameborder="0" allow="autoplay" scrolling="no"></iframe>`;
    if (p.provider === 'vimeo') return `<iframe class="tl-embed-frame" src="https://player.vimeo.com/video/${p.id}" title="Vimeo" loading="lazy" frameborder="0" allow="autoplay; fullscreen; picture-in-picture" allowfullscreen></iframe>`;
    if (p.provider === 'bandcamp') return `<iframe class="tl-embed-frame tl-embed-bandcamp" src="https://bandcamp.com/EmbeddedPlayer/url=${encodeURIComponent(u)}/size=large/bgcol=faf8f3/linkcol=c2410c/tracklist=false/transparent=true/" title="Bandcamp" loading="lazy" frameborder="0" allow="encrypted-media"></iframe>`;
    if (p.provider === 'applemusic') { const am = u.match(/music\.apple\.com\/([a-z]{2}\/(?:album|playlist|song)\/[^/?#]+\/[0-9]+)/i); if (am) return `<iframe class="tl-embed-frame tl-embed-apple" src="https://embed.music.apple.com/${am[1]}" title="Apple Music" loading="lazy" frameborder="0" allow="autoplay; encrypted-media"></iframe>`; }
  }
  return null;
}

// A federated Klonkt audio post renders as "🎵 … listen on <link>". Embed the remote
// Klonkt player (its /embed?post=<slug>). A single-segment path = a Klonkt post slug
// (skips Mastodon /@user/123). The origin is whitelisted in the response CSP frame-src.
function klonktAudioEmbed(html, url) {
  if (!html || !url || html.indexOf('🎵') < 0) return null;
  let u; try { u = new URL(url); } catch { return null; }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') return null;
  const slug = u.pathname.replace(/^\/+|\/+$/g, '');
  if (!slug || slug.indexOf('/') >= 0) return null; // single segment only
  const src = u.origin + '/embed?post=' + encodeURIComponent(slug);
  // Drop the now-redundant "🎵 … listen on <site>" line — the embedded player below shows it.
  const content = html.replace(/<p>🎵[\s\S]*?<\/p>\s*/i, '');
  return { origin: u.origin, embedUrl: src, content, html: `<iframe class="tl-embed-frame tl-embed-klonkt" src="${src}" title="Audio" loading="lazy" frameborder="0" allow="autoplay; encrypted-media"></iframe>` };
}

/**
 * FEP-633c §5.3-style gated feature: may this account see previews of links
 * that point OUTSIDE the fediverse? For a ward that is the guardians' call.
 *
 * Applied at SERVE time on every surface, the way the app's inbox read already
 * does it (routes/activitypub.js): a card the client merely hides has still
 * been delivered.
 */
function gateFilms(site, rows) {
  if (!rows.length || filmsAllowedFor(site)) return rows;
  return rows.map((r) => {
    if (!r?.media_json?.includes('"film"')) return r;
    let list = [];
    try { list = JSON.parse(r.media_json); } catch { return r; }
    return Array.isArray(list) ? { ...r, media_json: JSON.stringify(list.filter((m) => !m?.film)) } : r;
  });
}

function gateEmbeds(site, rows) {
  if (!site || !rows.length) return rows;
  if (embedsAllowedFor(site)) return rows;
  return rows.map((r) => (r && r.embed_json ? { ...r, embed_json: null } : r));
}

function isWardSite(site) {
  try { return !!site && Guardianship.listGuardians(site.slug).length > 0; } catch { return false; }
}
function embedsAllowedFor(site) {
  return !site || Guardianship.externalEmbedsAllowed(site.external_embeds, isWardSite(site));
}
/**
 * May a third-party PLAYER run inside this page? (FEP-633c 5.6, the heavier
 * sibling of the preview gate.) This was the hole: the player iframe is built
 * from the note's content by timelineEmbedHtml, on a path that never touched
 * gateEmbeds. A ward whose guardians had allowed nothing still got the full
 * YouTube player on the web, while the app showed nothing at all: the heavy
 * thing open, the light thing shut. Playback also requires the preview gate,
 * because you cannot play what you may not see.
 */
// Een PeerTube-video speelt direct in het Nieuws (shaer-t5o8). Bij een ward gaat
// dat door de videopoort, net als in de app; is die dicht, dan blijft over wat er
// al was: de speler van PeerTube, achter de poort voor spelers van derden.
function filmsAllowedFor(site) {
  return !site || Guardianship.wardGateAllowed(site.gate_video, isWardSite(site));
}

function playbackAllowedFor(site) {
  if (!site) return true;
  if (!embedsAllowedFor(site)) return false;
  return Guardianship.externalPlaybackAllowed(site.external_playback, isWardSite(site));
}

function clipMediaText(raw, max = 80) {
  const s = String(raw || '').replace(/\s+/g, ' ').trim();
  if (s.length <= max) return s;
  const cut = s.slice(0, max - 1);
  const sp = cut.lastIndexOf(' ');
  return (sp > max * 0.55 ? cut.slice(0, sp) : cut).trimEnd() + '\u2026';
}

function parseIsoDuration(raw) {
  if (typeof raw === 'number' && Number.isFinite(raw) && raw > 0) return Math.round(raw);
  if (typeof raw !== 'string') return 0;
  const trimmed = raw.trim();
  if (/^\d+(?:\.\d+)?$/.test(trimmed)) return Math.round(Number(trimmed));
  const m = trimmed.match(/^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?$/i);
  if (!m) return 0;
  return Math.round((Number(m[1] || 0) * 3600) + (Number(m[2] || 0) * 60) + Number(m[3] || 0));
}

function extractKlonktTrackNames(html) {
  if (!html || html.indexOf('🎵') < 0) return [];
  const block = String(html).match(/<p>🎵([\s\S]*?)<\/p>/i);
  if (!block) return [];
  const names = [];
  const re = /<a\b[^>]*#track-[^>]*>([\s\S]*?)<\/a>/gi;
  let m;
  while ((m = re.exec(block[1]))) {
    const plain = m[1]
      .replace(/<[^>]+>/g, ' ')
      .replace(/&amp;/g, '&').replace(/&quot;/g, '"').replace(/&#39;|&apos;/g, "'")
      .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&nbsp;/g, ' ');
    const clean = clipMediaText(plain, 80);
    if (clean) names.push(clean);
  }
  return names;
}

function extractContentTitle(html) {
  if (!html) return '';
  const m = String(html).match(/<p>\s*<(?:strong|b)>([\s\S]*?)<\/(?:strong|b)>\s*<\/p>/i)
    || String(html).match(/<(?:h[1-3]|strong|b)>([\s\S]*?)<\/(?:h[1-3]|strong|b)>/i);
  if (!m) return '';
  const plain = m[1]
    .replace(/<[^>]+>/g, ' ')
    .replace(/&amp;/g, '&').replace(/&quot;/g, '"').replace(/&#39;|&apos;/g, "'")
    .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&nbsp;/g, ' ');
  return clipMediaText(plain, 80);
}

// Welke speler hoort bij deze link? Alleen provider en ref; titel en plaatje
// komen erbij in extractTimelineEmbed.
function timelineEmbedAt(u) {
  let p;
  try { p = AudioEmbedService.detectProvider(u); } catch { p = null; }
  if (p) {
    if (p.provider === 'youtube') return { provider: 'youtube', ref: p.ref || (p.isPlaylist ? 'list:' + p.id : p.id), url: u, rawUrl: u };
    if (p.provider === 'spotify') return { provider: 'spotify', ref: `spotify:${p.type}:${p.id}`, url: u, rawUrl: u };
    if (p.provider === 'soundcloud') return { provider: 'soundcloud', ref: p.url || u, url: p.url || u, rawUrl: u };
    if (p.provider === 'vimeo') return { provider: 'vimeo', ref: p.id, url: u, rawUrl: u };
    if (p.provider === 'applemusic') return { provider: 'applemusic', ref: u, url: u, rawUrl: u };
    if (p.provider === 'bandcamp') return { provider: 'bandcamp', ref: u, url: u, rawUrl: u };
  }
  const td = u.match(/^https?:\/\/(?:listen\.)?tidal\.com\/(?:browse\/)?(track|album|playlist|video)\/([A-Za-z0-9_-]+)/i);
  if (td) return { provider: 'tidal', ref: `tidal:${td[1].toLowerCase()}:${td[2]}`, url: u, rawUrl: u };
  const dz = u.match(/^https?:\/\/(?:www\.)?deezer\.com\/(?:[a-z-]+\/)?(track|album|playlist|episode)\/(\d+)/i);
  if (dz) return { provider: 'deezer', ref: `deezer:${dz[1].toLowerCase()}:${dz[2]}`, url: u, rawUrl: u };
  const pt = u.match(/^https?:\/\/([\w.-]+(?::\d+)?)\/(?:w|videos\/watch)\/([\w-]{6,})/i);
  if (pt) return { provider: 'peertube', ref: pt[2], url: `https://${pt[1]}/videos/embed/${pt[2]}`, rawUrl: u };
  return null;
}

// Zelfde stuk media? Een ref die een adres is (SoundCloud, Bandcamp, Apple
// Music) vergelijken we zonder query, hash en slot-slash: dezelfde track komt
// met en zonder ?si= of utm-staart langs.
function sameTimelineEmbed(a, b) {
  if (!a || !b || a.provider !== b.provider) return false;
  if (a.ref === b.ref) return true;
  const plain = (ref) => {
    try {
      const u = new URL(ref);
      return (u.host.replace(/^(www|m)\./i, '') + u.pathname.replace(/\/+$/, '')).toLowerCase();
    } catch { return null; }
  };
  const pa = plain(a.ref);
  return !!pa && pa === plain(b.ref);
}

function extractTimelineEmbed(html, embedJson, extraUrls = []) {
  const candidates = [];
  if (html) {
    const re = /href=["']([^"']+)["']/gi;
    let m;
    while ((m = re.exec(html))) candidates.push(m[1].replace(/&amp;/g, '&'));
  }
  let embMeta = null;
  if (embedJson) {
    try { embMeta = typeof embedJson === 'string' ? JSON.parse(embedJson) : embedJson; } catch { embMeta = null; }
    if (embMeta && typeof embMeta.url === 'string') candidates.push(embMeta.url);
  }
  if (Array.isArray(extraUrls)) {
    for (const u of extraUrls) if (typeof u === 'string' && u) candidates.push(u);
  }
  // De opgeslagen kaart hoort bij EEN link: die van toen hij werd opgehaald.
  // Staat er na een bewerking een andere video in de post, dan speelde die
  // onder de titel en het plaatje van de oude (Robins melding, 9-12-2026).
  // Titel en plaatje van de kaart dus alleen bij dezelfde media.
  const cardEmbed = embMeta && typeof embMeta.url === 'string' ? timelineEmbedAt(embMeta.url) : null;
  const seen = new Set();
  for (const raw of candidates) {
    const u = String(raw || '').trim();
    if (!u || seen.has(u)) continue;
    seen.add(u);
    const found = timelineEmbedAt(u);
    if (!found) continue;
    const card = sameTimelineEmbed(found, cardEmbed) ? embMeta : null;
    return { ...found, title: card?.title || extractContentTitle(html), cover: card?.media?.[0]?.url || '' };
  }
  return null;
}

function extractTimelineMedia(row) {
  let list = [];
  try { list = JSON.parse(row?.media_json || '[]'); } catch { list = []; }
  if (!Array.isArray(list)) list = [];
  const imgs = list.filter((m) => m && m.url && /^https?:\/\//i.test(m.url) && (!m.type || /^image\//i.test(m.type)));
  const fallbackCover = imgs[0]?.url || '';
  const authorName = clipMediaText(row?.author_name || '', 60);
  const mix = list.find((m) => m && m.mixtape && Array.isArray(m.mixtape.orderedItems) && m.mixtape.orderedItems.length)?.mixtape;
  if (mix) {
    const cover = (typeof mix.image?.url === 'string' && /^https?:\/\//i.test(mix.image.url)) ? mix.image.url : fallbackCover;
    const credit = clipMediaText(mix.artist_credit?.[0]?.credit || authorName || '', 60);
    const tracks = [];
    for (const item of mix.orderedItems.slice(0, 100)) {
      if (!item || typeof item.url !== 'string' || !/^https?:\/\//i.test(item.url)) continue;
      const type = String(item.mediaType || item.type || 'audio/mpeg');
      const isVideo = /^video\//i.test(type);
      const dur = parseIsoDuration(item.duration);
      tracks.push({
        index: tracks.length,
        title: clipMediaText(item.name || item.title || '', 80) || `Track ${tracks.length + 1}`,
        artist: credit || authorName,
        cover,
        type: /^(?:audio|video)\//i.test(type) ? type : 'audio/mpeg',
        isVideo,
        url: item.url,
        ...(dur > 0 ? { duration: dur } : {}),
      });
    }
    if (tracks.length) {
      const mixTitle = clipMediaText(mix.name || '', 80) || 'Mixtape';
      return {
        mixtape: true,
        title: mixTitle,
        album: mixTitle,
        artist: credit || authorName,
        cover,
        tracks,
      };
    }
  }
  const klonktNames = extractKlonktTrackNames(row?.content);
  const contentTitle = extractContentTitle(row?.content);
  const playable = list.filter((m) => m && typeof m.url === 'string' && /^https?:\/\//i.test(m.url)
    && typeof m.type === 'string' && /^(?:audio|video)\//i.test(m.type));
  const tracks = playable.slice(0, 100).map((m, i) => {
    const isVideo = /^video\//i.test(m.type);
    const dur = parseIsoDuration(m.duration);
    const cover = (typeof m.poster === 'string' && /^https?:\/\//i.test(m.poster)) ? m.poster : fallbackCover;
    const fallbackTitle = klonktNames[i] || (playable.length === 1 ? contentTitle : '') || (isVideo ? 'Video' : `Track ${i + 1}`);
    return {
      index: i,
      title: clipMediaText(m.name || '', 80) || fallbackTitle,
      artist: authorName,
      cover,
      type: m.type,
      isVideo,
      url: m.url,
      ...(m.film ? { film: true } : {}),
      ...(m.hls ? { hls: m.hls } : {}),
      ...(dur > 0 ? { duration: dur } : {}),
    };
  });
  const albumTitle = contentTitle || authorName || 'Audio';
  return {
    mixtape: false,
    title: tracks.length === 1 ? tracks[0].title : (tracks.length > 1 ? albumTitle : ''),
    album: tracks.length > 1 ? albumTitle : '',
    artist: authorName,
    cover: tracks[0]?.cover || fallbackCover,
    tracks,
  };
}

function fediMediaForRow(row, { allowed, moreBase, postUrl, t }) {
  if (!row?.id) return { fediMedia: null, fediQueueJson: '' };
  const media = extractTimelineMedia(row);
  if (media.tracks.length) {
    const badge = hubMediaBadge({ mixtape: media.mixtape, tracks: media.tracks }, t);
    const tracks = media.tracks.map((tr) => ({
      index: tr.index,
      title: tr.title,
      artist: tr.artist || media.artist || '',
      cover: tr.cover || media.cover || '',
      type: tr.type || '',
      isVideo: !!tr.isVideo,
      ...(tr.duration > 0 ? { duration: tr.duration } : {}),
      ...(tr.hls ? { hls: true } : {}),   // Safari vraagt dan &hls=1 (embed-player.js)
      url: moreBase + '/news/media?note=' + encodeURIComponent(row.id) + '&track=' + tr.index,
      postUrl,
    }));
    return {
      fediMedia: { ...media, badge, embed: null, stripUrl: null },
      fediQueueJson: JSON.stringify({
        albumName: (media.mixtape || media.tracks.length > 1) ? (media.album || media.title || '') : '',
        asTape: !!media.mixtape,
        tracks,
      }),
    };
  }
  const emb = allowed ? extractTimelineEmbed(row.content, row.embed_json, [row.url, row.id]) : null;
  if (!emb) return { fediMedia: null, fediQueueJson: '' };
  const badge = hubMediaBadge({ embed: emb, tracks: [] }, t);
  const title = clipMediaText(emb.title || badge || emb.provider, 80);
  const cover = emb.cover || media.cover || '';
  return {
    fediMedia: {
      mixtape: false,
      title,
      album: '',
      artist: media.artist,
      cover,
      tracks: [],
      embed: emb,
      badge,
      stripUrl: emb.rawUrl || emb.url || null,
    },
    fediQueueJson: JSON.stringify({
      albumName: '',
      asTape: false,
      tracks: [{
        index: 0,
        title,
        artist: media.artist || '',
        cover,
        embed: { provider: emb.provider, ref: emb.ref, url: emb.url },
        postUrl,
      }],
    }),
  };
}

function pageTimeline(site, res, rawRows, { dashboard = false, usePlayer = dashboard, moreBase = '', postUrl = '' } = {}) {
  const cspOrigins = new Set();
  const rows = gateFilms(site, gateEmbeds(site, rawRows));
  const hasMore = rows.length > FEED_PAGE;
  // Players (a third party's engine inside our page) ride the playback gate;
  // a Klonkt site's own audio embed is ours and stays.
  const mayPlay = playbackAllowedFor(site);
  const trFn = res?.locals?.t;
  const timeline = rows.slice(0, FEED_PAGE).map((p) => {
    let content = p.content;
    let embedHtml = null;
    let embedUrl = null;
    let fediMedia = null;
    let fediQueueJson = '';
    if (usePlayer) {
      const fm = fediMediaForRow(p, {
        allowed: mayPlay,
        moreBase,
        postUrl: postUrl || (moreBase + '/news/preview'),
        t: trFn,
      });
      fediMedia = fm.fediMedia;
      fediQueueJson = fm.fediQueueJson;
      if (fediMedia?.tracks?.length && content && content.indexOf('🎵') >= 0) {
        content = content.replace(/<p>🎵[\s\S]*?<\/p>\s*/i, '');
      }
    }
    if (!fediQueueJson) {
      embedHtml = mayPlay ? timelineEmbedHtml(p.content) : null;
      if (!embedHtml) {
        const k = klonktAudioEmbed(p.content, p.url);
        if (k) { embedHtml = k.html; content = k.content; embedUrl = k.embedUrl; cspOrigins.add(k.origin); }
      }
    }
    // embedUrl = the player's direct /embed?post=… URL. Surfaced so the view can offer a
    // top-level "open the player" link that works even when a browser shield/CSP blocks
    // the cross-site iframe (a full-page navigation is not a cross-site frame).
    let poll = null;
    if (p.poll_json) { try { poll = JSON.parse(p.poll_json); } catch { /* ignore */ } }
    const item = { ...p, content, embedHtml, embedUrl, fediMedia, fediQueueJson, poll };
    // Een live-update vervangt alleen een item waarvan dit verandert (shaer-1lt4).
    item.liveHash = createHash('sha1').update(JSON.stringify(item)).digest('base64url').slice(0, 16);
    return item;
  });
  // Option A: allow the followed Klonkt sites' player iframes (you follow them) by
  // extending ONLY this response's CSP frame-src. The global policy stays locked down.
  if (cspOrigins.size) {
    const csp = res.getHeader('Content-Security-Policy');
    if (csp) {
      const extra = [...cspOrigins].join(' ');
      res.setHeader('Content-Security-Policy', String(csp).replace(/frame-src ([^;]*)/i, (m, g) => `frame-src ${g} ${extra}`));
    }
  }
  return { timeline, hasMore };
}

const dashboardFilters = ['latest', 'today', 'yesterday', 'likes', 'video', 'audio', 'post'];
const dashboardTargets = { 'fd-contacts': 'contacts', 'reader-feed': 'feed', 'fd-message-pane': 'messages' };
router.get('/news/preview/revisions', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  res.set('Cache-Control', 'private, no-store');
  // Zonder since is er nog geen beginpunt: alleen de cursor, geen achterstand.
  const since = Number(req.query.since);
  const feed = Number.isSafeInteger(since) && since >= 0
    ? liveEvents(db, dashboardFeedTopic(site.slug), since)
    : { seq: liveEventSeq(db), events: [], overflow: false };
  res.json({ ...dashboardRevisions(db, site.slug), seq: feed.seq, events: feed.events, ...(feed.overflow ? { overflow: true } : {}) });
});

const HUB_PROVIDER_LABELS = {
  youtube: 'YouTube · Video',
  vimeo: 'Vimeo · Video',
  peertube: 'PeerTube · Video',
  spotify: 'Spotify',
  soundcloud: 'SoundCloud',
  applemusic: 'Apple Music',
  bandcamp: 'Bandcamp',
  tidal: 'Tidal',
  deezer: 'Deezer',
};

function hubMediaBadge(item, t) {
  if (!item) return '';
  const tr = typeof t === 'function' ? t : (k) => ({
    'tl.hub_type_mixtape': 'Mixtape',
    'tl.hub_type_video': 'Video',
    'tl.hub_type_audio': 'Audio',
  }[k] || k);
  if (item.mixtape) return tr('tl.hub_type_mixtape');
  if (item.tracks?.some(tr => tr.isVideo)) return tr('tl.hub_type_video');
  if (item.tracks?.length) return tr('tl.hub_type_audio');
  const p = String(item.embed?.provider || '').toLowerCase();
  if (!p) return '';
  return HUB_PROVIDER_LABELS[p] || (p.charAt(0).toUpperCase() + p.slice(1));
}

function hubQueueJson(item, { allowed, moreBase, hubBefore, actor, postUrl }) {
  if (!allowed || !item?.id) return '';
  const hubPlay = (trackIndex, recentRef = '') => ({
    url: moreBase + '/hub/played',
    post: item.id,
    track: trackIndex,
    ...(hubBefore ? { before: hubBefore } : {}),
    ...(actor ? { actor } : {}),
    ...(item.mixtape ? { tape: true } : {}),
    ...(recentRef ? { ref: recentRef } : {}),
  });
  if (item.tracks?.length) {
    const cleanAlbum = (item.mixtape || item.tracks.length > 1)
      ? clipMediaText(item.album || item.title || item.author?.name || '', 80)
      : clipMediaText(item.album || '', 80);
    return JSON.stringify({
      albumName: cleanAlbum,
      asTape: !!item.mixtape,
      tracks: item.tracks.map(track => ({
        index: track.index,
        title: clipMediaText(track.title || item.title || 'Untitled', 80),
        artist: clipMediaText(track.artist || item.author?.name || '', 60),
        cover: item.image || '',
        type: track.type || '',
        isVideo: !!track.isVideo,
        // De lengte gaat mee: daar telt de speler een bandje mee op (shaer-dype).
        ...(track.duration > 0 ? { duration: track.duration } : {}),
        url: moreBase + '/hub/audio?post=' + encodeURIComponent(item.id) + '&track=' + track.index
          + (hubBefore ? '&before=' + encodeURIComponent(hubBefore) : '')
          + (actor ? '&actor=' + encodeURIComponent(actor) : '')
          + (track.recentRef ? '&ref=' + encodeURIComponent(track.recentRef) : ''),
        hubPlay: hubPlay(track.index, track.recentRef || ''),
        postUrl,
      })),
    });
  }
  if (item.embed?.provider) {
    return JSON.stringify({
      albumName: clipMediaText(item.album || '', 80),
      asTape: false,
      tracks: [{
        index: 0,
        title: clipMediaText(item.title || item.embed.provider, 80),
        artist: clipMediaText(item.author?.name || '', 60),
        cover: item.image || '',
        embed: item.embed,
        hubPlay: hubPlay(0),
        postUrl,
      }],
    });
  }
  return '';
}

const MAX_HUB_SEARCH_PAGES = 6;
const MAX_HUB_SEARCH_ITEMS = 20;

function stripHubHtml(html) {
  return String(html || '')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#39;|&apos;/gi, "'")
    .replace(/&nbsp;/gi, ' ');
}

function hubItemMatchesQuery(item, terms) {
  if (!terms.length) return true;
  const parts = [
    item?.title,
    item?.album,
    item?.warning,
    item?.author?.name,
    item?.author?.url,
    stripHubHtml(item?.content),
    item?.embed?.provider,
    item?.embed?.title,
    item?.embed?.url,
    item?.mixtape ? 'mixtape cassette' : '',
  ];
  if (Array.isArray(item?.tracks)) {
    for (const track of item.tracks) {
      parts.push(track?.title, track?.artist);
      if (track?.isVideo) parts.push('video');
      else if (track?.url) parts.push('audio');
    }
  }
  const haystack = parts.filter(Boolean).join(' ').toLowerCase();
  return terms.every((term) => haystack.includes(term));
}

async function loadHubFeed(site, { actor, hubBefore, hubPost = '', fq = '' }) {
  if (hubPost) {
    const found = await hubPostItem(hubPost, actor, hubBefore);
    const item = found?.item || null;
    const mine = item && site ? ActivityPubService.getReactionsFor(site.slug, [item.id]) : new Map();
    const hydrated = item ? { ...item, ...mine.get(item.id) } : null;
    return {
      hub: hubConnectData(site),
      hubBefore: '',
      hubPost,
      focusedPost: hydrated,
      selectedChannel: found?.channel || null,
      hubNews: { before: null, items: hydrated ? [hydrated] : [] },
      hubPlaybackAllowed: playbackAllowedFor(site),
    };
  }
  const terms = fq ? fq.toLowerCase().split(/\s+/).filter(Boolean) : [];
  if (terms.length) {
    const matched = [];
    const seenIds = new Set();
    const seenCursors = new Set([hubBefore || '']);
    let cursor = hubBefore || '';
    let selectedChannel = null;
    let nextBefore = null;
    let firstOk = false;
    for (let pageIdx = 0; pageIdx < MAX_HUB_SEARCH_PAGES; pageIdx++) {
      const page = actor ? await hubChannel(actor, cursor) : await hubNews(cursor);
      if (!page) {
        if (!firstOk) {
          return {
            hub: hubConnectData(site),
            hubBefore,
            hubPost: '',
            focusedPost: null,
            selectedChannel: null,
            hubNews: null,
            hubPlaybackAllowed: playbackAllowedFor(site),
          };
        }
        nextBefore = null;
        break;
      }
      firstOk = true;
      if (!selectedChannel && page.channel) selectedChannel = page.channel;
      for (const item of page.items) {
        const key = item.id || `${pageIdx}:${matched.length}`;
        if (seenIds.has(key)) continue;
        seenIds.add(key);
        if (hubItemMatchesQuery(item, terms)) {
          matched.push({ ...item, _hubBefore: cursor });
        }
      }
      const pageNext = page.before || null;
      if (!pageNext || seenCursors.has(pageNext)) {
        nextBefore = null;
        break;
      }
      seenCursors.add(pageNext);
      nextBefore = pageNext;
      if (matched.length >= MAX_HUB_SEARCH_ITEMS) break;
      cursor = pageNext;
    }
    const mine = site ? ActivityPubService.getReactionsFor(site.slug, matched.map(item => item.id)) : new Map();
    return {
      hub: hubConnectData(site),
      hubBefore,
      hubPost: '',
      focusedPost: null,
      selectedChannel,
      hubNews: { before: nextBefore, items: matched.map(item => ({ ...item, ...mine.get(item.id) })) },
      hubPlaybackAllowed: playbackAllowedFor(site),
    };
  }
  const data = actor ? await hubChannel(actor, hubBefore) : await hubNews(hubBefore);
  const mine = data && site ? ActivityPubService.getReactionsFor(site.slug, data.items.map(item => item.id)) : new Map();
  return {
    hub: hubConnectData(site),
    hubBefore,
    hubPost: '',
    focusedPost: null,
    selectedChannel: data?.channel || null,
    hubNews: data && { ...data, items: data.items.map(item => ({ ...item, ...mine.get(item.id) })) },
    hubPlaybackAllowed: playbackAllowedFor(site),
  };
}

const hubTargets = { 'fd-hub-channels': 'channels', 'reader-feed': 'feed' };
router.get('/hub', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const actor = typeof req.query.actor === 'string' ? req.query.actor.trim().slice(0, 2048) : '';
  const hubPost = typeof req.query.post === 'string' ? req.query.post.trim().slice(0, 2048) : '';
  const hubBefore = typeof req.query.hubBefore === 'string' && /^[\w-]{1,160}$/.test(req.query.hubBefore) ? req.query.hubBefore : '';
  const q = typeof req.query.q === 'string' ? req.query.q.trim().slice(0, 120) : '';
  const fq = typeof req.query.fq === 'string' ? req.query.fq.trim().slice(0, 250) : '';
  const rawOffset = Number(req.query.hubOffset);
  const hubOffset = Number.isSafeInteger(rawOffset) && rawOffset > 0 ? rawOffset : 0;
  const hubSeed = typeof req.query.hubSeed === 'string' && /^[a-zA-Z0-9]{1,16}$/.test(req.query.hubSeed) ? req.query.hubSeed : '';
  const moreBase = res.locals.siteUrlBase || '';
  const hubUrl = moreBase + '/hub';
  const hubFeedUrl = (changes = {}) => {
    const params = new URLSearchParams();
    if (typeof req.query.layout === 'string' && req.query.layout) params.set('layout', req.query.layout);
    for (const [k, v] of Object.entries({ actor, q, fq, hubOffset, hubSeed, hubBefore, ...changes })) {
      if (v && !(k === 'hubOffset' && Number(v) === 0)) params.set(k, String(v));
    }
    return hubUrl + (params.size ? '?' + params : '');
  };
  const target = req.get('HX-Target');
  const pane = req.get('HX-Request') === 'true' && Object.hasOwn(hubTargets, target) ? hubTargets[target] : '';
  const allowed = playbackAllowedFor(site);
  const common = {
    dashboard: true, hubPage: true, privatePage: true,
    hub: hubConnectData(site),
    actor, hubPost, q, fq, hubOffset, hubSeed, hubUrl, hubFeedUrl, moreBase, hubPlaybackAllowed: allowed,
    hubMediaBadge: (item, trFn) => hubMediaBadge(item, trFn || res.locals.t),
    hubQueueJson: (item) => hubQueueJson(item, {
      allowed, moreBase, hubBefore: typeof item?._hubBefore === 'string' ? item._hubBefore : hubBefore, actor,
      postUrl: item?.id
        ? hubFeedUrl({ post: item.id, actor: item.author?.url || actor || '', hubBefore: '' })
        : hubFeedUrl(),
    }),
    movedTo: ActivityPubService.movedLock(site).movedTo || res.locals.movedTo || null,
  };
  res.set('X-Robots-Tag', 'noindex, nofollow');
  if (!pane || pane === 'channels') {
    common.hubChannelsData = await hubChannels({ offset: hubOffset, seed: hubSeed, q });
    if (common.hubChannelsData?.seed && !common.hubSeed) common.hubSeed = common.hubChannelsData.seed;
  }
  if (!pane || pane === 'feed') {
    Object.assign(common, await loadHubFeed(site, { actor, hubBefore, hubPost, fq }));
  }
  if (!pane) {
    common.hubRecent = await hubRecentPlays();
  }
  if (pane) {
    res.set('X-Klonkt-Pane', pane);
    const views = { channels: 'partials/hub-channels', feed: 'partials/dashboard-hub' };
    return renderPage(req, res, views[pane], { ...common, fragmentOnly: true });
  }
  return renderPage(req, res, 'previews/hub-desktop', {
    ...common, pageTitleKey: 'tl.hub_title', bodyClass: 'on-special on-fedi-desktop on-klonkt-hub',
    pageJs: 'news feed-photos fediverse-dashboard', mayReply: res.locals.mayReply,
  });
});

// Veilige stream-proxy voor Hub- en Fediverse-audio/video: alleen bekende
// HTTPS-media uit de Hub-catalogus of eigen ap_timeline wordt opgehaald
// (incl. Range-requests voor vlot video-seeken).
const MAX_HUB_MEDIA_BYTES = 250 * 1024 * 1024;
async function proxySafeMedia(req, res, resolved) {
  try {
    const reqHeaders = { Accept: 'audio/*, video/*, */*' };
    if (typeof req.headers.range === 'string' && /^bytes=\d*-\d*$/i.test(req.headers.range.trim())) {
      reqHeaders.Range = req.headers.range.trim();
    }
    const upstream = await safeFetch(resolved.url, {
      headers: reqHeaders,
      signal: AbortSignal.timeout(30000),
    });
    if (!upstream.ok && upstream.status !== 206) return res.sendStatus(502);
    const len = Number(upstream.headers.get('content-length') || 0);
    if (len > MAX_HUB_MEDIA_BYTES) return res.sendStatus(413);
    const rawCt = String(upstream.headers.get('content-type') || '').split(';')[0].trim().toLowerCase();
    const okCt = !rawCt || rawCt.startsWith('audio/') || rawCt.startsWith('video/') || rawCt === 'application/ogg' || rawCt === 'application/octet-stream';
    if (!okCt) return res.sendStatus(502);
    const ct = rawCt.startsWith('audio/') || rawCt.startsWith('video/') || rawCt === 'application/ogg'
      ? rawCt
      : (resolved.type || 'audio/mpeg');
    const outHeaders = { 'Content-Type': ct, 'Cache-Control': 'private, max-age=300', 'X-Content-Type-Options': 'nosniff' };
    for (const h of ['content-range', 'accept-ranges', 'content-length']) {
      const v = upstream.headers.get(h);
      if (v) outHeaders[h] = v;
    }
    res.status(upstream.status === 206 ? 206 : 200).set(outHeaders);
    if (!upstream.body) return res.end();
    const stream = Readable.fromWeb(upstream.body);
    req.on('close', () => { try { stream.destroy(); } catch {} });
    stream.on('error', () => { if (!res.headersSent) res.sendStatus(502); else res.end(); });
    return stream.pipe(res);
  } catch {
    return res.sendStatus(502);
  }
}

router.get('/hub/audio', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!playbackAllowedFor(site)) return res.sendStatus(403);
  const post = typeof req.query.post === 'string' ? req.query.post.trim() : '';
  const trackIdx = Number(req.query.track ?? 0);
  const before = typeof req.query.before === 'string' && /^[\w-]{1,160}$/.test(req.query.before) ? req.query.before : '';
  const actor = typeof req.query.actor === 'string' ? req.query.actor.trim().slice(0, 2048) : '';
  const ref = typeof req.query.ref === 'string' && /^[A-Za-z0-9_-]{1,32}$/.test(req.query.ref) ? req.query.ref : '';
  if (!post || !Number.isSafeInteger(trackIdx) || trackIdx < 0 || trackIdx >= 100) return res.sendStatus(400);
  const resolved = await resolveHubTrack(post, trackIdx, before, actor, ref);
  if (!resolved) return res.sendStatus(404);
  return proxySafeMedia(req, res, resolved);
});

function lookupTimelineMediaRow(siteSlug, noteId) {
  let row = db.prepare('SELECT media_json, author_name FROM ap_timeline WHERE slug = ? AND id = ?').get(siteSlug, noteId);
  if (row) return row;
  try {
    row = db.prepare('SELECT media_json, actor_name AS author_name FROM ap_mentions WHERE slug = ? AND object_uri = ?').get(siteSlug, noteId);
    if (row) return row;
  } catch { /* oude database zonder kolom */ }
  try {
    row = db.prepare(`
      SELECT i.media_json, i.actor_name AS author_name
        FROM ap_interactions i
        JOIN posts p ON p.id = i.post_id
        JOIN sites s ON s.id = p.site_id
       WHERE s.slug = ? AND i.kind = 'reply' AND i.object_uri = ?
       LIMIT 1
    `).get(siteSlug, noteId);
    if (row) return row;
  } catch { /* oude database zonder kolom */ }
  return null;
}

router.get('/news/media', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const noteId = typeof req.query.note === 'string' ? req.query.note.trim() : '';
  const trackIdx = Number(req.query.track ?? 0);
  if (!site || !noteId || !Number.isSafeInteger(trackIdx) || trackIdx < 0 || trackIdx >= 100) return res.sendStatus(400);
  let row = null;
  try {
    row = lookupTimelineMediaRow(site.slug, noteId)
      || (playbackAllowedFor(site) ? await handedOver(site, noteId) : null);
  } catch {
    return res.sendStatus(500);
  }
  if (!row) return res.sendStatus(404);
  const media = extractTimelineMedia(row);
  const resolved = media.tracks.find((tr) => tr.index === trackIdx);
  if (!resolved?.url) return res.sendStatus(404);
  if (resolved.film && !filmsAllowedFor(site)) return res.sendStatus(403);
  if (resolved.hls) {
    return sendRemoteVideo(req, res, resolved.hls, { asList: req.query.hls === '1',
      self: `${res.locals.siteUrlBase || ''}/news/media?note=${encodeURIComponent(noteId)}&track=${trackIdx}` });
  }
  return proxySafeMedia(req, res, resolved);
});

router.get('/hub/recent', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const moreBase = res.locals.siteUrlBase || '';
  const hubUrl = moreBase + '/hub';
  const allowed = playbackAllowedFor(site);
  const hubRecent = await hubRecentPlays({ fresh: true });
  res.set('Cache-Control', 'private, no-store');
  return renderPage(req, res, 'partials/hub-recent-plays', {
    fragmentOnly: true,
    privatePage: true,
    hubUrl,
    hubRecent,
    hubMediaBadge: (item, trFn) => hubMediaBadge(item, trFn || res.locals.t),
    hubQueueJson: (item) => {
      const p = new URLSearchParams();
      if (item?.author?.url) p.set('actor', item.author.url);
      if (item?.id) p.set('post', item.id);
      const itemPostUrl = hubUrl + (p.size ? '?' + p : '');
      return hubQueueJson(item, { allowed, moreBase, hubBefore: '', actor: item?.author?.url || '', postUrl: itemPostUrl });
    },
  });
});

// Telt een vanuit een normale Klonkt afgespeeld Hub-nummer of bandje ook mee
// in de speelcijfers van hub.klonkt.com, via een server-side proxy zodat
// ruwe bron-URL's nooit in de browser belanden.
router.post('/hub/played', requireSiteManager, express.json({ limit: '4kb' }), async (req, res) => {
  const site = res.locals.site;
  if (!playbackAllowedFor(site)) return res.sendStatus(403);
  const post = typeof req.body?.post === 'string' ? req.body.post.trim() : '';
  const trackIdx = Number(req.body?.track ?? 0);
  const before = typeof req.body?.before === 'string' && /^[\w-]{1,160}$/.test(req.body.before) ? req.body.before : '';
  const actor = typeof req.body?.actor === 'string' ? req.body.actor.trim().slice(0, 2048) : '';
  const tape = typeof req.body?.tape === 'boolean' ? req.body.tape : null;
  const recentRef = typeof req.body?.ref === 'string' && /^[A-Za-z0-9_-]{1,32}$/.test(req.body.ref) ? req.body.ref : '';
  if (!post || !Number.isSafeInteger(trackIdx) || trackIdx < 0 || trackIdx >= 100) return res.sendStatus(400);
  const ref = await resolveHubPlayRef(post, trackIdx, before, actor, { tape, recentRef });
  if (!ref) return res.sendStatus(404);
  try {
    const upstream = await safeFetch(HubInvite.hubUrl() + '/played', {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: 'ref=' + encodeURIComponent(ref),
      signal: AbortSignal.timeout(8000),
    }, 0);
    if (!upstream.ok && upstream.status !== 429) return res.sendStatus(502);
    invalidateHubRecentPlays();
    return res.sendStatus(204);
  } catch {
    return res.sendStatus(502);
  }
});

router.get('/news/preview', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const moreBase = res.locals.siteUrlBase || '';
  const hubBefore = typeof req.query.hubBefore === 'string' && /^[1-9]\d{0,17}$/.test(req.query.hubBefore) ? req.query.hubBefore : '';
  if (req.query.hub === '1') {
    return res.redirect(302, moreBase + '/hub' + (hubBefore ? '?hubBefore=' + encodeURIComponent(hubBefore) : ''));
  }
  const filter = dashboardFilters.includes(req.query.filter) ? req.query.filter : 'latest';
  const q = typeof req.query.q === 'string' ? req.query.q.trim().slice(0, 250) : '';
  const actor = typeof req.query.actor === 'string' ? req.query.actor.slice(0, 2048) : '';
  const rawOffset = Number(req.query.offset);
  const offset = Number.isSafeInteger(rawOffset) && rawOffset > 0 ? rawOffset : 0;
  const dashboardUrl = moreBase + '/news/preview';
  const feedUrl = (changes = {}) => {
    const params = new URLSearchParams();
    if (typeof req.query.layout === 'string' && req.query.layout) params.set('layout', req.query.layout);
    for (const [k,v] of Object.entries({ filter, q, actor, ...changes })) {
      if (v && !(k === 'filter' && v === 'latest')) params.set(k, v);
    }
    return dashboardUrl + (params.size ? '?' + params : '');
  };
  const target = req.get('HX-Target');
  const pane = req.get('HX-Request') === 'true' && Object.hasOwn(dashboardTargets, target) ? dashboardTargets[target] : '';
  const revisions = dashboardRevisions(db, site?.slug);
  const common = {
    dashboard: true, privatePage: true, filter, q, actor, offset, pageSize: FEED_PAGE,
    dashboardUrl, feedUrl, moreBase, revisions, success: null, error: null, movedTo: res.locals.movedTo || null,
  };
  res.set('X-Robots-Tag', 'noindex, nofollow');
  const connectPanel = req.query.panel === 'connect';
  if (!pane || pane === 'contacts') {
    Object.assign(common, connectPageData(site, moreBase, true));
    common.connectSuccess = connectPanel && typeof req.query.success === 'string' ? req.query.success : null;
    common.connectError = connectPanel && typeof req.query.error === 'string' ? req.query.error : null;
  }
  if (!pane || pane === 'feed') {
    const contact = site && actor && (common.connections || ActivityPubService.listConnections(site.slug, { includePending: true }))
      .find(person => person.actor_uri === actor);
    const rows = site ? dashboardTimeline(site.slug, {
      filter, q, actor, offset, limit: FEED_PAGE + 1, timezone: getSetting('timezone') || undefined,
    }) : [];
    if (rows.length) {
      await enrichTimelineAudio(rows, {
        persist: site ? (id, mediaJson) => {
          db.prepare('UPDATE ap_timeline SET media_json = ? WHERE slug = ? AND id = ?').run(mediaJson, site.slug, id);
        } : null,
      });
      await enrichTimelineImages(rows);
    }
    Object.assign(common, pageTimeline(site, res, rows, { dashboard: true, moreBase, postUrl: feedUrl() }));
    if (actor) {
      const post = rows.find(row => row.author_uri === actor);
      if (contact || post) {
        const handle = contact ? contactHandle(contact) : post.author_handle || ActivityPubService.deriveHandle(actor);
        common.selectedActor = {
          handle, name: contact?.name || post?.author_name || handle,
          icon: contact?.icon || post?.author_icon,
          url: safeUrl(contact?.url || post?.author_url || actor),
        };
      }
    }
  }
  if (!pane || pane === 'messages') {
    const count = pane && Number(req.query.messageCount);
    const limit = Number.isSafeInteger(count) ? Math.min(1000, Math.max(FEED_PAGE, count)) : FEED_PAGE;
    Object.assign(common, {
      // Gesprekken die de lezer met "Meer laden" helemaal opende, blijven heel.
      inbox: inboxPageData(site, 0, limit, new Set(queryValues(req.query.full))), guardianOffers: pendingGuardianOffers(site),
      openThread: req.query.openThread,
      messageSuccess: !pane && !connectPanel && req.query.success, messageError: !pane && !connectPanel && req.query.error,
    });
  }
  if (pane) {
    res.set('X-Klonkt-Pane', pane);
    const views = { contacts: 'partials/dashboard-contacts', feed: 'pages/news', messages: 'partials/dashboard-messages' };
    return renderPage(req, res, views[pane], { ...common, fragmentOnly: true, messageBellOob: pane === 'messages' });
  }
  if (site) ActivityPubService.refreshStaleDisplaysSoon(site.slug);
  return renderPage(req, res, 'previews/fediverse-desktop', {
    ...common, pageTitleKey: 'tl.title', bodyClass: 'on-special on-fedi-desktop',
    dashboardSection: connectPanel ? 'connect' : common.openThread ? 'berichten' : 'krant',
    pageJs: 'news messages reply-editor feed-photos fediverse-dashboard', mayReply: res.locals.mayReply,
  });
});

router.get('/news', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const append = req.query.append === '1';
  const offset = Math.max(0, parseInt(req.query.offset, 10) || 0);
  const moreBase = res.locals.siteUrlBase || '';
  const rows = site ? ActivityPubService.getTimeline(site.slug, FEED_PAGE + 1, offset) : [];
  if (rows.length) {
    await enrichTimelineAudio(rows, {
      persist: site ? (id, mediaJson) => {
        db.prepare('UPDATE ap_timeline SET media_json = ? WHERE slug = ? AND id = ?').run(mediaJson, site.slug, id);
      } : null,
    });
  }
  const { timeline, hasMore } = pageTimeline(site, res, rows,
    { usePlayer: true, moreBase, postUrl: moreBase + '/news' });
  if (append) {
    return renderPage(req, res, 'partials/news-append', { timeline, hasMore, nextOffset: offset + FEED_PAGE, moreBase });
  }
  renderPage(req, res, 'pages/news', {
    pageJs: 'news',
    pageTitle: 'News', bodyClass: 'on-special',
    timeline, hasMore, nextOffset: offset + FEED_PAGE, moreBase,
    success: req.query.success || null, error: req.query.error || null,
  });
});

// Volgend — manage the accounts you follow (+ per-account auto-boost toggles).
// Connect = who you follow + who follows you, merged into one page with direction
// (following →, follower ←, mutual ↔) and per-account delivery health. Replaces the
// separate Following/Followers pages, which redirect here so old links keep working.
function connectDisplay(person) {
  const handle = person.handle || ActivityPubService.deriveHandle(person.actor_uri);
  const display = person.name || handle || person.actor_uri;
  return {
    handle, display, initial: display.replace(/^@/, '').charAt(0).toUpperCase(),
    profileUrl: safeUrl(person.url || person.actor_uri),
  };
}

function hubConnectData(site, ward = isWardSite(site)) {
  if (!site) return null;
  const pub = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const actorUrl = ActivityPubService.actorId(pub, site.slug);
  const handle = ActivityPubService.deriveHandle(actorUrl).replace(/^@/, '');
  const onHub = HubInvite.onHub(site.slug);
  const pendingFollow = !onHub && Guardianship.follows.listForWard(site.slug)
    .some((f) => f.status === 'pending' && HubInvite.isHubActor(f.follower_uri));
  const inviteExpires = !onHub ? HubInvite.inviteExpiresAt(site.slug) : 0;
  const invited = inviteExpires > 0;
  return {
    url: HubInvite.hubUrl(),
    onHub,
    ward,
    handle,
    actorUrl,
    invited,
    inviteExpires,
    pendingFollow,
    checking: !onHub && (invited || pendingFollow),
  };
}

async function prepareHubJoin(site) {
  const pub = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const actorUrl = ActivityPubService.actorId(pub, site.slug);
  const handle = ActivityPubService.deriveHandle(actorUrl).replace(/^@/, '');
  const hub = HubInvite.hubUrl();
  const isWard = Guardianship.listGuardians(site.slug).length > 0;

  if (!isWard) {
    const wacht = Guardianship.follows.listForWard(site.slug)
      .find((f) => f.status === 'pending' && HubInvite.isHubActor(f.follower_uri));
    if (wacht) {
      await ActivityPubService.acceptGatedFollow(wacht);
      Guardianship.follows.remove(wacht.id);
      return { mode: 'accepted', handle, actorUrl, hub, isWard };
    }
  }
  HubInvite.invite(site.id);
  return { mode: 'invited', handle, actorUrl, hub, isWard };
}

async function hubStatusSnapshot(site, { fresh = false } = {}) {
  const base = hubConnectData(site);
  if (!base) return null;
  const movedTo = ActivityPubService.movedLock(site).movedTo || null;
  let channel = null;
  if (!movedTo) {
    channel = await lookupHubChannel(base.actorUrl, base.handle.split('@')[1] || '', { fresh });
  }
  let state = 'idle';
  if (movedTo) state = 'moved';
  else if (base.onHub && channel) state = 'live';
  else if (base.onHub) state = 'syncing';
  else if (base.pendingFollow && base.ward) state = 'pending_guardian';
  else if (base.invited || base.pendingFollow) state = 'checking';

  return {
    ...base,
    movedTo,
    state,
    channel: channel ? {
      actor: channel.actor,
      name: channel.name,
      handle: channel.handle,
      verified: !!channel.verified,
      trackCount: Number(channel.track_count) || 0,
      detached: !!channel.detached,
    } : null,
    addFormUrl: `${base.url}/?add=${encodeURIComponent(base.handle)}`,
    channelFormUrl: `${base.url}/?klonkt=${encodeURIComponent(base.handle)}`,
  };
}

function connectPageData(site, moreBase, dashboard = false) {
  const connectAction = path => moreBase + path + (dashboard ? '?dashboard=1' : '');
  const connectFormAttrs = dashboard
    ? 'data-connect-post hx-boost="true" hx-target="#fd-contacts" hx-swap="outerHTML show:none"'
    : '';
  const guardians = site ? Guardianship.listGuardians(site.slug) : [];
  const statuses = site ? new Map(
    Guardianship.availability.statusesFor(site.slug, guardians.map(g => g.other_uri), Date.now())
      .map(status => [status.id, status]),
  ) : new Map();
  const myGuardians = guardians.map(g => ({
    handle: g.other_handle?.startsWith('@') ? g.other_handle : ActivityPubService.deriveHandle(g.other_uri),
    availability: statuses.get(g.other_uri)?.['shaer:availability'] || 'active',
    awayUntil: statuses.get(g.other_uri)?.['shaer:awayUntil'] || null,
  }));
  const connections = site ? ActivityPubService.listConnections(site.slug, { includePending: dashboard }) : [];
  return {
    connections, myGuardians, connectDisplay, connectAction, connectFormAttrs,
    // Voor wards ligt de beslissing bij hun guardians.
    followRequests: site && !guardians.length ? Guardianship.follows.listForWard(site.slug) : [],
    sentFollowRequests: site ? listSentFollowRequests(site.slug) : [],
    approveFollowers: !!site?.approve_followers,
    hub: hubConnectData(site, guardians.length > 0),
    movedTo: ActivityPubService.movedLock(site).movedTo,
  };
}

router.get('/connect', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (site) ActivityPubService.refreshStaleDisplaysSoon(site.slug);
  renderPage(req, res, 'pages/connect', {
    ...connectPageData(site, res.locals.siteUrlBase || ''), pageTitleKey: 'tl.connect',
    bodyClass: 'on-special', privatePage: true,
    success: req.query.success || null, error: req.query.error || null,
  });
});

// Gebruik dezelfde beheeracties in de losse pagina en in het Connect-paneel.
function connectResult(req, res, query = '', anchor = '', status = 302) {
  const base = res.locals.siteUrlBase || '';
  if (req.query.dashboard === '1') {
    return res.redirect(303, `${base}/news/preview?panel=connect${query ? '&' + query : ''}#connect`);
  }
  return res.redirect(status, `${base}/connect${query ? '?' + query : ''}${anchor}`);
}

router.get('/following', requireSiteManager, (req, res) => res.redirect(`${res.locals.siteUrlBase || ''}/connect`));
router.get('/followers', requireSiteManager, (req, res) => res.redirect(`${res.locals.siteUrlBase || ''}/connect`));

router.post('/followers/:id/remove', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (!site) return connectResult(req, res);
  const ok = ActivityPubService.removeFollower(site.slug, parseInt(req.params.id, 10) || 0);
  return connectResult(req, res, ok
    ? 'success=' + encodeURIComponent('Volger verwijderd')
    : 'error=' + encodeURIComponent('Volger niet gevonden'));
});

// De poort zelf aan- of uitzetten, op de plek waar de verzoeken toch al
// staan (Robins wens, 18-8: "op de connect is logischer").
router.post('/connect/approve-followers', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (site && !Guardianship.listGuardians(site.slug).length) {
    db.prepare('UPDATE sites SET approve_followers = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
      .run(req.body.on ? 1 : 0, site.id);
  }
  return connectResult(req, res);
});

// [Add to HUB] (Robin, 30-9): zet deze klonkt op de Klonkt Hub.
//
// De knop stuurt je naar het aanmeldformulier van de hub, vooraf ingevuld met
// je eigen handle; aanmelden blijft daar een eigen klik. Hier gebeurt het
// deel dat de hub niet kan: de eigenaar geeft alvast zijn ja voor de Follow
// die daarop volgt, zodat hij straks niet zijn eigen aanmelding hoeft goed te
// keuren (zie services/hub-invite.js).
//
// Staat er al een verzoek van de hub te wachten -- iemand meldde je eerder
// aan -- dan is deze klik precies het ja waar dat verzoek op wacht, en hoef je
// niet langs het formulier. Bij een WARD nooit: daar beslissen de guardians.
router.post('/connect/add-to-hub', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return connectResult(req, res);
  if (ActivityPubService.movedLock(site).movedTo) {
    return connectResult(req, res, 'error=' + encodeURIComponent('Dit account is verhuisd'));
  }
  const { mode, handle, hub } = await prepareHubJoin(site);
  if (mode === 'accepted') {
    return res.redirect(303, `${hub}/?klonkt=${encodeURIComponent(handle)}`);
  }
  return res.redirect(303, `${hub}/?add=${encodeURIComponent(handle)}`);
});

router.get('/hub/status', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  res.set('Cache-Control', 'private, no-store');
  const snap = await hubStatusSnapshot(site, { fresh: true });
  return res.json(snap);
});

router.post('/hub/join', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  if (isViewer(req.session?.user)) return res.sendStatus(403);
  if (ActivityPubService.movedLock(site).movedTo) {
    return res.status(400).json({ ok: false, error: 'moved' });
  }
  const { mode, handle, hub } = await prepareHubJoin(site);
  let submitted = mode === 'accepted';
  let hubMessage = '';
  if (mode === 'invited') {
    try {
      const r = await safeFetch(`${hub}/submit`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/x-www-form-urlencoded',
          'HX-Request': 'true',
          Accept: 'text/html, application/json',
        },
        body: new URLSearchParams({ domain: handle }).toString(),
        signal: AbortSignal.timeout(8000),
      }, 0);
      submitted = r.ok;
      if (r.ok) {
        const body = await r.text().catch(() => '');
        hubMessage = body.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 220);
      }
    } catch {
      submitted = false;
    }
  }
  const status = await hubStatusSnapshot(site, { fresh: true });
  return res.json({
    ok: true,
    submitted,
    hubMessage,
    fallbackUrl: `${hub}/?add=${encodeURIComponent(handle)}`,
    status,
  });
});

router.post('/hub/leave', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  if (isViewer(req.session?.user)) return res.sendStatus(403);
  HubInvite.clearInvite(site.id);
  for (const follower of ActivityPubService.listFollowers(site.slug)) {
    if (HubInvite.isHubActor(follower.actor_uri)) {
      ActivityPubService.removeFollower(site.slug, follower.id);
    }
  }
  for (const pending of Guardianship.follows.listForWard(site.slug)) {
    if (pending.status === 'pending' && HubInvite.isHubActor(pending.follower_uri)) {
      Guardianship.follows.remove(pending.id);
      ActivityPubService.meldNietLangerVolger(site.slug, pending.follower_uri);
    }
  }
  const status = await hubStatusSnapshot(site, { fresh: true });
  return res.json({ ok: true, status });
});

router.post('/sent-follow-requests/retract', requireSiteManager, async (req, res, next) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  try {
    const result = await retractFollowRequest(site, req.body.actor_uri, req.body.id);
    if (result.error) {
      if (req.query.dashboard !== '1') return res.sendStatus(result.status);
      return connectResult(req, res, 'error=' + encodeURIComponent('Verzoek kon niet worden ingetrokken'));
    }
    const feedback = req.query.dashboard === '1' ? 'success=' + encodeURIComponent('Verzoek ingetrokken') : '';
    return connectResult(req, res, feedback, '#sent-follow-requests', 303);
  } catch (error) {
    next(error);
  }
});

// Opnieuw versturen (shaer-jyon). De melding zegt of het ook aankwam: "verstuurd"
// bij een server die niet opneemt is precies het gokken dat dit moet beëindigen.
router.post('/sent-follow-requests/resend', requireSiteManager, async (req, res, next) => {
  const site = res.locals.site;
  if (!site) return res.sendStatus(404);
  try {
    const result = await resendFollowRequest(site, req.body.actor_uri);
    const [kind, key] = result.error ? ['error', 'tl.folreq_resend_failed']
      : result.held ? ['success', result.decision === 'denied' ? 'tl.folreq_resend_denied' : 'tl.folreq_resend_held']
        : ['success', result.delivery === 'sent' ? 'tl.folreq_resent' : 'tl.folreq_resent_queued'];
    return connectResult(req, res, `${kind}=${encodeURIComponent(i18nT(pageLang(req), key))}`, '', 303);
  } catch (error) {
    next(error);
  }
});

// De eigenaarspoort beslist (Robins wens, 18-8): accepteer of weiger een
// volgverzoek dat door approve_followers is vastgehouden. Bewust NIET voor
// wards — daar beslissen de guardians, en deze route weigert dan hard, zodat
// hij geen sluiproute naast die poort wordt.
router.post('/follow-requests/:decision', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const { decision } = req.params;
  if (!site || !['approve', 'deny'].includes(decision)) return connectResult(req, res);
  if (Guardianship.listGuardians(site.slug).length) {
    return connectResult(req, res, 'error=' + encodeURIComponent('Volgverzoeken lopen via je guardians'));
  }
  const pending = Guardianship.follows.getPending(String(req.body.id || ''));
  if (!pending || pending.ward_slug !== site.slug || pending.status !== 'pending') {
    return connectResult(req, res, 'error=' + encodeURIComponent('Verzoek niet gevonden'));
  }
  if (pending.quorum === 'owner') {
    const result = await decideOwnerFollowRequest(site, pending.id, decision === 'approve' ? 'approve' : 'reject');
    if (result.error) return connectResult(req, res, 'error=' + encodeURIComponent('Verzoek niet gevonden'));
  } else {
    if (decision === 'approve') await ActivityPubService.acceptGatedFollow(pending);
    else await ActivityPubService.rejectGatedFollow(pending);
    Guardianship.follows.remove(pending.id);
  }
  return connectResult(req, res, 'success=' + encodeURIComponent(
    decision === 'approve' ? 'Volger geaccepteerd' : 'Verzoek geweigerd'));
});

router.post('/news/follow', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const handle = (req.body.handle || '').toString();
  let q = 'success=' + encodeURIComponent('Volgverzoek verstuurd');
  if (site && handle.trim()) {
    try {
      const r = await ActivityPubService.followActor(site, handle, !!req.body.auto_boost);
      // 'moved' is geen mislukking maar een weigering met een reden, en die reden
      // hoort de gebruiker te lezen. "Volgen mislukt" laat hem zoeken naar een
      // storing die er niet is.
      if (r && r.error === 'moved') q = 'error=' + encodeURIComponent(`Dit account is verhuisd naar ${r.movedTo}. Volgen doe je daarvandaan.`);
      else if (r && r.error) q = 'error=' + encodeURIComponent(r.error === 'not_found' ? 'Account niet gevonden' : (r.error === 'unreachable' ? 'Server onbereikbaar' : 'Volgen mislukt'));
      // Een DERDE uitkomst, niet gelukt en niet mislukt (shaer-p729). "Je volgt
      // nu X" zeggen terwijl het verzoek bij de guardians ligt is de leugen die
      // deze poort waardeloos maakt: het kind denkt dat het gebeurd is.
      else if (r && r.held) q = 'success=' + encodeURIComponent(r.status === 'denied' ? 'Je guardians hebben dit geweigerd' : 'Je verzoek ligt bij je guardians');
      else {
        q = 'success=' + encodeURIComponent('Je volgt nu ' + ((r && r.name) || handle));
      }
    } catch (e) { q = 'error=' + encodeURIComponent('Volgen mislukt'); }
  }
  return connectResult(req, res, q);
});

// ── Je volglijst meenemen ─────────────────────────────────────────
//
// Zonder dit was verhuizen halfslachtig: de Move vertelt je VOLGERS waar je heen
// ging, maar niets vertelde JOU wie jij volgde. Die lijst stond alleen in de
// database die je achterlaat.
router.get('/news/following.csv', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const { followingCsv } = await import('../services/ArchiveExportService.js');
  const csv = site ? followingCsv(site.slug) : null;
  if (!csv) return res.redirect('/connect?error=' + encodeURIComponent('Je volgt nog niemand'));
  res.set('Content-Type', 'text/csv; charset=utf-8');
  res.set('Content-Disposition', `attachment; filename="following-${site.slug}.csv"`);
  // Privé: dit is de lijst van wie jij volgt, niets voor een cache onderweg.
  res.set('Cache-Control', 'private, no-store');
  res.send(csv);
});

// Een bestand OF geplakte tekst. Multer leest een multipart-formulier, en dat
// bevat allebei: het bestandsveld en het tekstveld. In het geheugen, niet op
// schijf: dit is een lijstje adressen van een paar kilobyte dat na het lezen
// niets meer te zoeken heeft op de server.
const followingCsvUpload = multer({
  storage: multer.memoryStorage(),
  limits: { fileSize: 512 * 1024, files: 1 },
}).single('csvfile');

router.post('/news/following/import', requireSiteManager, followingCsvUpload, async (req, res) => {
  const site = res.locals.site;
  // Een geupload bestand wint van het plakveld: wie een bestand kiest bedoelt dat.
  const csv = (req.file && req.file.buffer)
    ? req.file.buffer.toString('utf8').replace(/^﻿/, '')   // BOM eraf; Excel zet die erin
    : ((req.body && req.body.csv) || '');
  // Terug naar waar je vandaan kwam. Sinds 14-8 staat dit formulier op
  // /admin/migrate (Robin: alle migratie-opties bij elkaar); terugspringen naar
  // Connect is dan desorienterend. Alleen een eigen pad, geen open redirect.
  const terug = /^\/[A-Za-z0-9/_-]*$/.test(String(req.body.next || '')) ? String(req.body.next) : '/connect';
  if (!site || !String(csv).trim()) return res.redirect(terug + '?error=' + encodeURIComponent('Geen lijst ontvangen'));

  const { importFollowing } = await import('../services/ArchiveImportService.js');
  // followActor als followFn: die doet de webfinger, stuurt de Follow en zet
  // auto_boost meteen goed. Zo blijft er één pad naar een volgrelatie.
  const r = await importFollowing(site, csv, {
    followFn: async (s, adres, uitgelicht) => {
      const uit = await ActivityPubService.followActor(s, adres, !!uitgelicht);
      // followActor meldt een fout als VELD, niet als exception. Zonder deze
      // vertaling telde een onvindbaar account gewoon als geslaagd mee.
      if (uit && uit.error) throw new Error(uit.error);
      return true;
    },
  });

  const delen = [`${r.gevolgd} gevolgd`];
  if (r.overgeslagen) delen.push(`${r.overgeslagen} overgeslagen`);
  if (r.mislukt.length) {
    const namen = r.mislukt.slice(0, 3).map((m) => m.adres).join(', ');
    delen.push(`${r.mislukt.length} mislukt (${namen}${r.mislukt.length > 3 ? '…' : ''})`);
  }
  // Terug naar /connect: daar staat het blok, /following is de oude pagina.
  res.redirect(terug + '?' + (r.mislukt.length ? 'error=' : 'success=') + encodeURIComponent(delen.join(', ')));
});

router.post('/news/unfollow', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const actorUri = (req.body.actor_uri || '').toString();
  if (site && actorUri) { try { await ActivityPubService.unfollowActor(site, actorUri); } catch (e) { /* ignore */ } }
  return connectResult(req, res, 'success=' + encodeURIComponent('Ontvolgd'));
});

// Toggle "Featured" (show this account's posts in your Cirkel) on an account you follow.
router.post('/news/autoboost', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const actorUri = (req.body.actor_uri || '').toString();
  if (site && actorUri) ActivityPubService.setAutoBoost(site.slug, actorUri, !!req.body.auto_boost);
  return connectResult(req, res, 'success=' + encodeURIComponent(req.body.auto_boost ? 'Uitgelicht ✨' : 'Niet meer uitgelicht'));
});

// Like / unlike a feed post — a toggle. Fetch request → JSON {on} (stay on the page,
// no banner); no-JS → redirect back.
router.post('/news/like', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const note = (req.body.note || '').toString();
  let on = false;
  if (site && note) {
    on = !ActivityPubService.getReaction(site.slug, note).liked;
    try { await ActivityPubService.sendInteraction(site, on ? 'like' : 'unlike', note, (req.body.author || '').toString()); } catch (e) { /* ignore */ }
    ActivityPubService.setReaction(site.slug, note, 'like', on);
  }
  if (req.get('X-Requested-With') === 'fetch') return res.json({ ok: true, on });
  res.redirect('/news');
});

// Boost / unboost a feed post — a toggle. markBoosted also surfaces it in the Cirkel.
router.post('/news/boost', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const note = (req.body.note || '').toString();
  const author = (req.body.author || '').toString();
  let on = false;
  if (site && note) {
    on = !ActivityPubService.getReaction(site.slug, note).boosted;
    try { await ActivityPubService.sendInteraction(site, on ? 'boost' : 'unboost', note, author); } catch (e) { /* ignore */ }
    let resolvedNote = null;
    if (on) {
      try {
        resolvedNote = await Promise.race([
          ActivityPubService.resolveRemoteNote(note, { asSlug: site.slug }),
          new Promise((resolve) => setTimeout(() => resolve(null), 3000)),
        ]);
      } catch {
        resolvedNote = null;
      }
      if (!resolvedNote) {
        const hubItem = lookupHubItem(note);
        if (hubItem) {
          const titleHtml = hubItem.title ? `<p><strong>${escapeHtml(hubItem.title)}</strong></p>` : '';
          resolvedNote = {
            object_uri: note,
            actor_uri: hubItem.author?.url || author,
            actor_url: hubItem.author?.url || '',
            actor_handle: '',
            actor_name: hubItem.author?.name || '',
            actor_icon: hubItem.author?.icon || '',
            url: hubItem.url || note,
            content: titleHtml + (hubItem.content || ''),
            images: hubItem.images?.length ? hubItem.images.map((img) => img.url) : (hubItem.image ? [hubItem.image] : []),
            sensitive: !!hubItem.sensitive,
            cw: hubItem.warning || '',
            visibility: 'public',
          };
        }
      }
    }
    ActivityPubService.setReaction(
      site.slug,
      note,
      'boost',
      on,
      resolvedNote ? { flagUri: resolvedNote.object_uri, note: resolvedNote } : undefined,
    );
  }
  if (req.get('X-Requested-With') === 'fetch') return res.json({ ok: true, on });
  res.redirect((res.locals.siteUrlBase || '') + '/news');
});

// Vote on a fediverse poll (a Question in the feed). Owner-only, like the other interactions.
router.post('/news/vote', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  const note = (req.body.note || '').toString();
  let choice = req.body.choice;
  if (choice == null) choice = [];
  if (!Array.isArray(choice)) choice = [choice];
  if (site && note && choice.length) { try { await ActivityPubService.voteOnPoll(site, note, choice.map(String)); } catch (e) { /* ignore */ } }
  res.redirect('/news');
});

// Notifications inbox (new followers + replies/likes/boosts on your posts).
router.get('/notifications', requireSiteManager, (req, res) => res.redirect(`${res.locals.siteUrlBase || ''}/messages`));

// Blocking / defederation (owner-only).
router.get('/blocking', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const blocks = site ? ActivityPubService.listBlocks(site.slug) : [];
  renderPage(req, res, 'pages/blocks', { pageTitleKey: 'blk.list_title', bodyClass: 'on-special', blocks, success: req.query.success || null, error: req.query.error || null });
});

router.post('/blocking/add', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  let q = 'success=' + encodeURIComponent('Geblokkeerd');
  if (site) {
    try {
      const r = await ActivityPubService.blockTarget(site, (req.body.target || '').toString());
      if (r && r.error) q = 'error=' + encodeURIComponent(r.error === 'not_found' ? 'Account niet gevonden' : 'Voer een @handle of domein in');
      else q = 'success=' + encodeURIComponent(((r && r.label) || '') + ' geblokkeerd');
    } catch (e) { q = 'error=' + encodeURIComponent('Blokkeren mislukt'); }
  }
  const ref = req.get('Referer') || '';
  res.redirect((ref.includes('/news') ? '/news?' : '/blocking?') + q);
});

router.post('/blocking/remove', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  if (site) { try { ActivityPubService.unblock(site, (req.body.target || '').toString()).catch(() => {}); } catch (e) { /* ignore */ } }
  res.redirect('/blocking?success=' + encodeURIComponent('Deblokkeerd'));
});

// Activiteitenlog / Boosts (eigenaar-only): overzicht van eigen boosts, likes,
// reacties, posts, gevolgde accounts en blokkades.
router.get('/boosts', requireSiteManager, (req, res) => {
  const site = res.locals.site;
  const base = res.locals.siteUrlBase || '';
  const tab = String(req.query.tab || 'all');
  const q = String(req.query.q || '').trim().slice(0, 120);
  const offset = Math.max(0, parseInt(req.query.offset, 10) || 0);
  const log = ActivityLogService.getSiteActivityLog(site, { tab, q, offset, limit: 40, siteUrlBase: base });
  renderPage(req, res, 'pages/activity-log', {
    pageTitleKey: 'act.title',
    bodyClass: 'on-special',
    privatePage: true,
    log,
    offset,
    success: req.query.success || null,
    error: req.query.error || null,
  });
});

router.post('/boosts/undo', requireSiteManager, async (req, res) => {
  if (isViewer(req.session?.user)) return res.status(403).end();
  const site = res.locals.site;
  const base = res.locals.siteUrlBase || '';
  const kind = req.body.kind === 'like' ? 'like' : 'boost';
  const uri = String(req.body.uri || '').trim();
  const author = String(req.body.author || '').trim();
  const tab = String(req.body.tab || 'all');
  const q = String(req.body.q || '').trim();
  const params = new URLSearchParams();
  if (tab && tab !== 'all') params.set('tab', tab);
  if (q) params.set('q', q);

  if (site && uri) {
    try {
      await ActivityPubService.sendInteraction(site, kind === 'boost' ? 'unboost' : 'unlike', uri, author);
    } catch { /* lokaal intrekken gaat altijd door */ }
    ActivityPubService.setReaction(site.slug, uri, kind, false);
    params.set('success', kind === 'boost' ? 'Boost ingetrokken' : 'Like ingetrokken');
  }
  const qs = params.toString();
  res.redirect(`${base}/boosts${qs ? '?' + qs : ''}`);
});

// ==================== VIEW POST (last route â€” catches /:slug) ====================
router.get('/:slug', (req, res, next) => {
  if (RESERVED_SLUGS.has(req.params.slug)) return next();

  const site = res.locals.site;
  if (!site) return next(); // -> nette 404 catch-all

  const post = db.prepare(`
    SELECT p.*, u.username as author_username, u.avatar_url as author_avatar
    FROM posts p JOIN users u ON p.author_id = u.id
    WHERE p.site_id = ? AND p.slug = ?
  `).get(site.id, req.params.slug);

  if (!post) return next(); // unknown slug -> clean 404 catch-all

  // Permission to view: published OR (logged in + can edit)
  if (post.status !== 'published') {
    const canEdit = req.session?.user && PermissionsService.canEditPost(req.session.user, post, site);
    if (!canEdit) return res.status(403).send('Not published');
  }

  // Alleen voor de mensen erin (shaer-8zew): voor iedereen behalve de maker
  // dezelfde nette 404 als een onbekende slug, zoals /ap/notes/:id dat al doet.
  // Geen fan-poort: die zou de titel tonen en een login beloven die niets
  // opent -- een volger is geen deelnemer.
  if (post.ap_visibility === 'direct'
      && !(req.session?.user && PermissionsService.canEditPost(req.session.user, post, site))) {
    return next();
  }

  // Paid gate (klonkt-demo-aki): a paid post shows only a teaser to anyone who
  // is not the owner/editor. Checked BEFORE the fan gate: a post that is both
  // fan_only and paid unlocks with a passkey, not with a Klonkt-login, so the
  // paid gate wins (otherwise anonymous visitors land on the login gate and
  // never see the unlock button).
  const canEditThis = req.session?.user && PermissionsService.canEditPost(req.session.user, post, site);
  // A fresh unlock capability (?u=) from /paid/unlock lets a just-verified
  // supporter render the FULL post through this normal template (correct layout,
  // scoped styles, working audio). Short-lived signed blob, single post, not a
  // cookie and not stored.
  const _u = req.query.u ? verifyBlob(String(req.query.u)) : null;
  const _unlocked = _u && _u.purpose === 'unlocked' && _u.siteId === site.id && String(_u.post) === String(post.slug);
  if (post.paid && !canEditThis && !_unlocked) {
    const { newerPost, olderPost } = postNeighbors(site, post);
    const pgAudio = paidOpenAudioHtml(site, post, req);
    return renderPage(req, res, 'pages/paid-gate', {
    pageJs: 'paid-gate' + (pgAudio ? ' tape' : ''),
      pageTitle: post.title || 'Voor supporters',
      bodyClass: 'on-special',
      pgTitle: post.title || '',
      pgTeaser: paidTeaser(post),
      pgAudio,
      pgCents: paidRequiredCents(site.id, post),
      pgSlug: post.slug,
      pgPatronUrl: paidPatronUrl(site.id),
      newerPost,
      olderPost,
    });
  }

  // Fan-only preview (premium #3): full content only for logged-in fans.
  // Anonymous visitors get a clean login gate instead of the content (the title/
  // teaser may still appear elsewhere as a teaser).
  // Een bezoeker die via OpenWebAuth bewees @iemand@ergens te zijn EN deze site
  // volgt, is precies wie fan_only bedoelde. Die hoeft geen poort te zien.
  const _fediVolger = OWA.isFollowerOf(site.slug, OWA.guestActor(req));
  if (post.fan_only && !(req.session && req.session.user) && !_fediVolger) {
    // Same Newer/Older navigation as on a normal post, so the visitor doesn't get
    // stuck on the fan gate but can keep browsing.
    const { newerPost, olderPost } = postNeighbors(site, post);
    return renderPage(req, res, 'pages/fan-gate', {
      pageTitle: post.title || 'Alleen voor fans',
      bodyClass: 'on-special',
      fgTitle: post.title || '',
      fgNext: (res.locals.siteUrlBase || '') + '/' + post.slug,
      owaError: !!(req.query && req.query.owa_error),
      newerPost,
      olderPost,
    });
  }

  // Statistics: count the view (skips admins + unpublished own-preview).
  if (post.status === 'published') recordPostView(post, req);

  // Render content. Base = the pre-rendered ("baked") display HTML: #hashtags/URLs (and, later,
  // @mentions) linkified once at SAVE and cached in content_rendered — the ActivityPub `source`
  // model (content = raw source, kept for editing). Old posts with no baked copy fall back to
  // baking on the fly (cheap, no network). The dynamic layer (autoembed + [[track/album/
  // playlist]] + signed audio URLs) stays per-render on top, since it can't be cached.
  post.content_html = renderPostBodyHtml(site, post, req);

  if (post.tags) {
    try { post.tags = JSON.parse(post.tags); } catch { post.tags = []; }
  } else {
    post.tags = [];
  }

  // Native comments removed: social interaction is fediverse-only (see the
  // "From the fediverse" section below).

  // Prev / next chronological (kept for back-compat — "post-nav" feature
  // below the article still uses these as a simple linear navigation).
  const urlBaseFor = () => '';

  // Newer/Older across ALL posts (shared helper — also used by the fan gate).
  const { newerPost, olderPost } = postNeighbors(site, post);

  // ── Related posts: gedeelde tags, en anders wat in de tijd dichtbij ligt ──
  // Uit de eigen posts EN de Cirkel (shaer-69g2); het kiezen zelf staat in
  // services/related-posts.js. Kandidaten: de nieuwste en die rond de datum van
  // deze post (shaer-m9ba), zonder de buren die post-nav hierboven al toont.
  const rond = post.published_at || post.created_at;
  const buren = new Set([post.id, newerPost?.id, olderPost?.id].filter(Boolean));
  const eigenSql = (volgorde) => `
    SELECT id, slug, title, content, cover_image_url, cover_video_url, published_at, tags, nsfw, content_warning, fan_only, ap_visibility
    FROM posts
    WHERE site_id = ? AND status = 'published' AND ${nietDirectSql()}
    ORDER BY ${volgorde} LIMIT 50`;
  const eigenRijen = new Map();
  for (const p of [
    ...db.prepare(eigenSql('published_at DESC')).all(site.id),
    ...(rond ? db.prepare(eigenSql('ABS(julianday(published_at) - julianday(?)) ASC')).all(site.id, rond) : []),
  ]) if (!buren.has(p.id)) eigenRijen.set(p.id, p);
  const eigen = [...eigenRijen.values()].map(({ tags, content, ...p }) => ({
    ...p, title: eigenTitel({ ...p, content }), _urlBase: urlBaseFor(p), _tags: eigenTags(tags),
  }));

  // Dezelfde deur als /cirkel: staat ActivityPub uit, dan is er geen Cirkel.
  let cirkel = [];
  if (apEnabled()) {
    const ik = ActivityPubService.actorId((process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, ''), site.slug);
    const rijen = new Map();
    for (const r of [
      ...ActivityPubService.getCirkelPosts(site.slug, 50, 0),
      ...(rond ? ActivityPubService.getCirkelNear(site.slug, rond, 50) : []),
    ]) rijen.set(r.id, r);
    // Een eigen post die je zelf boostte staat al bij `eigen`.
    cirkel = cirkelKandidaten([...rijen.values()],
      (r) => r.author_uri === ik || papActorSuspended(r.author_uri));
  }
  const relatedPosts = kiesVerwant({ tags: eigenTags(post.tags), eigen, cirkel, rond });

  // Inbound fediverse activity (threaded) for this post.
  let fediverse = { thread: [], likeCount: 0, announceCount: 0, total: 0 };
  try {
    const _apBase = (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');
    fediverse = ActivityPubService.getInteractions(post.id, _apBase, site);
    // Stale-while-revalidate: render from cache now; refresh the remote thread in the
    // background (TTL-gated, non-blocking) so undelivered replies-to-replies fill in next view.
    if (res.locals.apEnabled !== false) ActivityPubService.maybeCrawlThread(post.id);
  } catch { /* non-fatal */ }
  // Owner/admin of this site may reply back to a fediverse interaction.
  const canManageSite = !!(req.session?.user && PermissionsService.canAdminSite(req.session.user, site));
  // Avatar for our own (outbound) fediverse replies = the site's profile photo.
  const siteAvatar = (site && site.profile_photo) ? site.profile_photo : null;

  renderPage(req, res, 'pages/post', {
    pageJs: 'post reply-editor tape' + (sharingOn() ? ' video-share' : ''),
    post,
    poll: ActivityPubService.ownPollView(post),
    newerPost,
    olderPost,
    relatedPosts,
    fediverse,
    canManageSite,
    siteAvatar,
    postHasPlayableAudio: ActivityPubService.hasPlayableAudio(post.content || '', site.id),
    musicLd: MusicMeta.build((process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, ''), site, post),
    pageTitle: post.title + ' - ' + site.title,
    socialDescr: post.excerpt || '',
    socialImage: post.cover_image_url || '',
    bodyClass: 'on-post',
  });
});

// ── Reply back to a fediverse interaction (site owner/admin only) ──
router.post('/posts/:slug/fedi-reply', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');
  const post = db.prepare('SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?').get(site.id, req.params.slug);
  if (!post) return res.status(404).send('Not found');
  const parent = ActivityPubService.getInteractionById(req.body.interaction_id);
  const text = (req.body.text || '').toString();
  const html = (req.body.content || '').toString();      // rich reply editor HTML (sanitized in deliverReply)
  let attachments = [];
  try { attachments = JSON.parse(req.body.attachments || '[]'); } catch { /* geen media */ }
  let mentions;   // undefined = geen balk meegestuurd (legacy addressing)
  try { if (req.body.mentions !== undefined) mentions = JSON.parse(req.body.mentions || '[]'); } catch { mentions = undefined; }
  if (parent && parent.post_id === post.id && (text.trim() || html.trim() || (Array.isArray(attachments) && attachments.length))) {
    try {
      await ActivityPubService.deliverReply(site, {
        postId: post.id, postSlug: post.slug, parent, text, html, attachments, mentions,
        language: (req.body.language || '').toString(),
      });
    } catch (e) { console.warn('[AP] reply send failed:', e.message); }
  }
  res.redirect(`${res.locals.siteUrlBase || ''}/${post.slug}#fediverse`);
});

// Owner likes/boosts a fediverse comment on their own post — directly as the
// site, no "your server" detour (mirrors /fedi-reply).
router.post('/posts/:slug/fedi-react', requireSiteManager, async (req, res) => {
  const site = res.locals.site;
  if (!site) return res.status(404).send('Site required');
  const post = db.prepare('SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?').get(site.id, req.params.slug);
  if (!post) return res.status(404).send('Not found');
  const parent = ActivityPubService.getInteractionById(req.body.interaction_id);
  const kind = req.body.kind === 'boost' ? 'boost' : 'like';
  if (parent && parent.post_id === post.id && parent.object_uri) {
    // Toggle: react, or retract it (Undo Announce / Undo Like) if already on.
    // De stand komt uit dezelfde bron als de knop die je zag; leest de toggle uit
    // de kolom en de knop uit de tussentabel, dan draait een divergentie de
    // richting om en stuur je een Undo voor iets dat nooit is verstuurd.
    const ik = ActivityPubService.getReaction(site.slug, parent.object_uri);
    const on = kind === 'boost' ? !ik.boosted : !ik.liked;
    ActivityPubService.sendInteraction(site, on ? kind : `un${kind}`, parent.object_uri, parent.actor_uri)
      .catch((e) => console.warn('[AP] reaction failed:', e.message));
    // De tussentabel is de waarheid (shaer-ipb), gesleuteld op object_uri -- net
    // als de Like die hierboven de fediverse in gaat. acted_* blijft voorlopig
    // als afgeleide meelopen, hetzelfde vangnet dat ap_timeline.liked na
    // shaer-9e9 is: pas weghalen als deze migratie een release heeft ingelopen.
    ActivityPubService.setReaction(site.slug, parent.object_uri, kind, on);
    if (kind === 'boost') ActivityPubService.setInteractionBoosted(parent.id, on);
    else ActivityPubService.setInteractionLiked(parent.id, on);
  }
  res.redirect(`${res.locals.siteUrlBase || ''}/${post.slug}#fediverse`);
});

export default router;
export { postNeighbors, extractTimelineEmbed };
