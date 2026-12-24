/**
 * Het videokanaal: zo verstaat PeerTube onze video's (shaer-3y5a.4).
 *
 * Een videopost gaat al de fediverse in als Note met een bijlage. Daar kan
 * PeerTube niets mee: het wil een `Video`, en die moet van een KANAAL zijn (een
 * Group die aan een account hangt). Zonder Group gooit het de video weg. Dus
 * heeft elke site er een naast zijn gewone actor:
 *
 *   /ap/users/<slug>          de site, zoals altijd
 *   /ap/users/<slug>/videos   zijn videokanaal, te volgen als <slug>.video@host
 *   /ap/videos/<id>           een video
 *
 * De punt in de naam kan niet in een slug, dus hij botst nooit met een site.
 *
 * WAT ERIN STAAT is wat iedereen mag lezen (openbaarSql), en dan alleen wat de
 * maker ook echt openbaar zette: niets betaalds, niets voor fans of vrienden,
 * niets stils. Een ward heeft geen kanaal, want volgen gaat hier zonder te
 * vragen; en Klonkt-PAP heeft er ook geen.
 *
 * WIE HET VOLGT krijgt video's en niet de gewone posts. Vandaar een eigen
 * tabel, om dezelfde reden als bij de muziekbibliotheek (luisteraars.js).
 *
 * De torrent en de tracker staan er niet in. De speler van PeerTube doet daar
 * niets mee, en wie daar kijkt heeft onze melding over IP-adressen nooit gezien.
 */
import fs from 'node:fs';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';
import { AP_CONTEXT, PUBLIC, actorId, guessMediaType, videoChannelId } from './ap-core.js';
import { deliverWithRetry, getOrCreateKeys } from './ap-transport.js';
import { listGuardians } from './guardianship/index.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';
import { openbaarSql } from './PostAccessService.js';
import { hostOf } from './SiteHost.js';
import { getVideo, posterPath, posterUrl, videoIdsIn, videoUrl } from './VideoStore.js';

// De werktuigen uit de dienstlaag; ActivityPubService vult ze onderaan.
let buildNote, channelUrls;
export function wireVideoChannel(deps) { ({ buildNote, channelUrls } = deps); }

const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const SUFFIX = '.video';

// Termen van PeerTube, zoals het ze zelf verklaart.
const VIDEO_CONTEXT = [...AP_CONTEXT, {
  pt: 'https://joinpeertube.org/ns#',
  sc: 'http://schema.org/',
  uuid: { '@type': 'sc:identifier', '@id': 'pt:uuid' },
  identifier: 'sc:identifier',
  language: 'sc:inLanguage',
  views: { '@type': 'sc:Number', '@id': 'pt:views' },
  state: { '@type': 'sc:Number', '@id': 'pt:state' },
  size: { '@type': 'sc:Number', '@id': 'pt:size' },
  commentsPolicy: { '@type': 'sc:Number', '@id': 'pt:commentsPolicy' },
  canReply: 'pt:canReply',
  downloadEnabled: { '@type': 'sc:Boolean', '@id': 'pt:downloadEnabled' },
  waitTranscoding: { '@type': 'sc:Boolean', '@id': 'pt:waitTranscoding' },
}];

const ownBase = () => (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
export const videoObjectId = (base, id) => `${base}/ap/videos/${id}`;

// ── Heeft deze site een kanaal? ───────────────────────────────────

export const hasChannel = (site) => !papEnabled() && !!site && (site.is_public ?? 1) === 1 && !listGuardians(site.slug).length;

/** De site achter `<slug>.video`, zoals WebFinger hem vraagt. */
export function siteOfHandle(user) {
  const u = String(user || '').toLowerCase();
  if (!u.endsWith(SUFFIX)) return null;
  const site = db.prepare('SELECT * FROM sites WHERE slug = ?').get(u.slice(0, -SUFFIX.length));
  return hasChannel(site) ? site : null;
}
export const channelHandle = (slug, base = ownBase()) => `@${slug}${SUFFIX}@${hostOf(base)}`;

/** De site achter een kanaal-uri van ONS, ook als dat kanaal dicht is. Null: het is er geen. */
export function siteOfChannel(uri) {
  const m = new RegExp('/ap/users/([^/?#]+)/videos$').exec(String(uri || ''));
  if (!m) return null;
  const slug = decodeURIComponent(m[1]);
  return uri === videoChannelId(ownBase(), slug) ? db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug) || null : null;
}

// ── Welke video's ─────────────────────────────────────────────────

const OPEN = `p.status = 'published' AND COALESCE(p.paid, 0) = 0 AND COALESCE(p.ap_visibility, '') <> 'quiet' AND ${openbaarSql('p.')}`;

/** Staat deze video in een openbare post op een site met een kanaal? Dan { id, video, post, site }. `except`: een post die net gewist wordt. */
export function publicVideo(id, except = null) {
  if (papEnabled() || !ID.test(id)) return null;
  const video = getVideo(id);
  // PeerTube neemt geen video aan zonder afmetingen of zonder beeld erbij.
  if (video?.status !== 'ready' || !video.width || !video.height || !fs.existsSync(posterPath(id))) return null;
  const posts = db.prepare(`SELECT p.* FROM posts p WHERE ${OPEN} AND instr(p.content, ?) > 0 AND p.id IS NOT ?
    ORDER BY COALESCE(p.published_at, p.created_at)`).all(videoUrl(id), except);
  for (const post of posts) {
    const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(post.site_id);
    if (hasChannel(site)) return { id, video, post, site };
  }
  return null;
}

/** Alles op dit kanaal, nieuwste eerst. */
export function channelVideos(site) {
  if (!hasChannel(site)) return [];
  const posts = db.prepare(`SELECT p.content FROM posts p WHERE p.site_id = ? AND ${OPEN} AND instr(p.content, '/media/video/') > 0
    ORDER BY COALESCE(p.published_at, p.created_at) DESC`).pluck().all(site.id);
  return [...new Set(posts.flatMap(videoIdsIn))].map((id) => publicVideo(id)).filter((v) => v?.site.id === site.id);
}

// ── Hoe het eruitziet ─────────────────────────────────────────────

export function buildChannel(base, site) {
  const id = videoChannelId(base, site.slug);
  const owner = actorId(base, site.slug);
  const photo = site.profile_photo && new URL(site.profile_photo, `${base}/`).href;
  return {
    '@context': AP_CONTEXT,
    id,
    type: 'Group',
    preferredUsername: `${site.slug}${SUFFIX}`,
    name: site.title || site.slug,
    summary: site.tagline || site.description || '',
    url: channelUrls(base, site).filter((l) => l.mediaType === 'text/html'),
    // PeerTube hangt een kanaal aan het account dat hier staat.
    attributedTo: [{ type: 'Person', id: owner }],
    manuallyApprovesFollowers: false,
    discoverable: true,
    inbox: `${owner}/inbox`,
    outbox: `${id}/outbox`,
    followers: `${id}/followers`,
    endpoints: { sharedInbox: `${base}/ap/inbox` },
    // Dezelfde sleutel als de site, onder een eigen id: het is dezelfde eigenaar.
    publicKey: { id: `${id}#main-key`, owner: id, publicKeyPem: getOrCreateKeys(site.slug).public_pem },
    ...(photo ? { icon: { type: 'Image', url: photo, mediaType: guessMediaType(photo) } } : {}),
  };
}

/** De tekst van de post zonder opmaak; een alinea blijft een alinea. */
function plainText(html) {
  return String(html || '').replace(/<video\b[\s\S]*?(?:<\/video>|\/>)/gi, '').replace(/\[\[[^\]]*\]\]/g, '')
    .split(/<br\b[^>]*>|<\/(?:p|div|li|h\d|blockquote|pre)>/i)
    .map((part) => HtmlSanitizerService.toPlainText(part)).filter(Boolean).join('\n\n');
}

/** PeerTube wil een titel van 3 tot 120 tekens, en een post hoeft er geen te hebben. */
function videoName(post, site, text) {
  const own = [post.title, text.split('\n')[0]].map((s) => String(s || '').trim()).find((s) => s.length >= 3);
  const name = own || `${site.title || site.slug} · ${String(post.published_at || post.created_at || '').slice(0, 10)}`;
  return name.length <= 120 ? name : `${name.slice(0, 119).trimEnd()}…`;
}

export function buildVideo(base, { id, video, post, site }) {
  const note = buildNote(base, site, post);
  const page = Array.isArray(note.url) ? note.url[0]?.href : note.url;
  const text = plainText(post.content);
  const posterWidth = Math.min(1280, video.width);
  return {
    '@context': VIDEO_CONTEXT,
    type: 'Video',
    id: videoObjectId(base, id),
    uuid: id,
    name: videoName(post, site, text),
    ...(text.length >= 3 ? { mediaType: 'text/markdown', content: text.slice(0, 9000) } : {}),
    duration: `PT${Math.max(0, Math.round(video.duration || 0))}S`,
    published: note.published,
    updated: new Date(post.updated_at || note.published).toISOString(),
    ...(post.language ? { language: { identifier: post.language, name: post.language } } : {}),
    sensitive: !!note.sensitive,
    ...(note.sensitive && note.summary ? { summary: note.summary } : {}),
    tag: (note.tag || []).filter((h) => h.type === 'Hashtag').map((h) => ({ ...h, name: h.name.replace(/^#/, '') }))
      .filter((h) => h.name.length >= 2 && h.name.length <= 30).slice(0, 5),
    views: 0,
    state: 1,                    // gepubliceerd
    waitTranscoding: false,
    downloadEnabled: false,
    commentsPolicy: 1,           // open: een reactie daar komt hier onder de post
    canReply: PUBLIC,
    attributedTo: [{ type: 'Person', id: actorId(base, site.slug) }, { type: 'Group', id: videoChannelId(base, site.slug) }],
    to: [PUBLIC],
    cc: [`${videoChannelId(base, site.slug)}/followers`],
    icon: [{ type: 'Image', url: base + posterUrl(id), mediaType: 'image/jpeg', width: posterWidth, height: 2 * Math.round((video.height * posterWidth) / video.width / 2) }],
    url: [
      { type: 'Link', mediaType: 'text/html', href: page },
      { type: 'Link', mediaType: 'video/mp4', href: base + videoUrl(id), width: video.width, height: video.height, size: video.size },
    ],
  };
}

export function buildAnnounce(base, { id, post, site }) {
  const channel = videoChannelId(base, site.slug);
  return {
    '@context': AP_CONTEXT,
    id: `${channel}/announces/${id}`,
    type: 'Announce',
    actor: channel,
    published: new Date(post.published_at || post.created_at || Date.now()).toISOString(),
    to: [PUBLIC],
    cc: [`${channel}/followers`],
    object: videoObjectId(base, id),
  };
}

/** Bij welke post hoort deze video-uri van ons? Een like of reactie daar is er een op de post. */
export function postOfVideoUri(uri) {
  const m = /\/ap\/videos\/([0-9a-f-]{36})(?:[?#]|$)/.exec(String(uri || ''));
  return (m && publicVideo(m[1])?.post.id) || null;
}

/**
 * Iemand plakt de link van een post in het zoekveld van PeerTube. Dat vraagt dan
 * de pagina op als ActivityPub en kan alleen met een Video uit de voeten; een
 * ander krijgt gewoon de Note. Vandaar dat we hier naar de naam kijken.
 */
export function videoForPeerTube(req, post) {
  if (!/^PeerTube\//.test(String(req.headers['user-agent'] || '')) || !/activity\+json/.test(String(req.headers.accept || ''))) return null;
  const id = videoIdsIn(post?.content).find((v) => publicVideo(v));
  return id ? `/ap/videos/${id}` : null;
}

// ── Volgers ───────────────────────────────────────────────────────

export function follow(slug, { actorUri, inbox, sharedInbox, handle }) {
  db.prepare(`INSERT INTO ap_video_followers (slug, actor_uri, inbox, shared_inbox, handle) VALUES (?,?,?,?,?)
    ON CONFLICT (slug, actor_uri) DO UPDATE SET inbox = excluded.inbox, shared_inbox = excluded.shared_inbox, handle = excluded.handle`)
    .run(slug, actorUri, inbox, sharedInbox || null, handle || null);
}
export const unfollow = (slug, actorUri) => db.prepare('DELETE FROM ap_video_followers WHERE slug = ? AND actor_uri = ?').run(slug, actorUri).changes > 0;
export const followerCount = (slug) => db.prepare('SELECT COUNT(*) FROM ap_video_followers WHERE slug = ?').pluck().get(slug);

/** Naar een inbox, als het kanaal (Accept, Announce) of als de site (Update, Delete: PeerTube wil daar het account zien). */
export function send(slug, inbox, activity) {
  return deliverWithRetry(slug, inbox, activity, `${activity.actor}#main-key`, getOrCreateKeys(slug).private_pem);
}

// ── Bijhouden ─────────────────────────────────────────────────────

/**
 * Na elke verandering aan een post: wat kent de buitenwereld van dit kanaal, en
 * wat klopt daar nog van? Een nieuwe openbare video wordt aangekondigd, een
 * bewerkte bijgewerkt, en wat niet meer openbaar is (gewist, betaald gemaakt,
 * uit de tekst gehaald) wordt ingetrokken.
 */
export function syncVideos(slug, postId, { edited = false, gone = false } = {}) {
  const base = ownBase();
  if (papEnabled() || !base) return;
  const known = db.prepare('SELECT video_id FROM ap_video_announced WHERE post_id = ?').pluck().all(postId);
  const post = gone ? null : db.prepare('SELECT * FROM posts WHERE id = ?').get(postId);
  const here = post ? videoIdsIn(post.content) : [];
  if (!known.length && !here.length) return;

  const inboxes = db.prepare('SELECT DISTINCT COALESCE(shared_inbox, inbox) FROM ap_video_followers WHERE slug = ?').pluck().all(slug).filter(Boolean);
  const tell = (activity) => { for (const inbox of inboxes) send(slug, inbox, activity).catch(() => { /* de wachtrij neemt het over */ }); };
  const me = actorId(base, slug);
  const stamp = Date.now();

  for (const id of new Set([...here, ...known])) {
    // Bij het wissen staat de post nog in de database; hier telt hij al niet meer.
    const found = publicVideo(id, gone ? postId : null);
    const now = found?.site.slug === slug ? found : null;
    const uri = videoObjectId(base, id);
    if (now) {
      const isNew = db.prepare('INSERT OR IGNORE INTO ap_video_announced (video_id, slug, post_id) VALUES (?,?,?)').run(id, slug, now.post.id).changes > 0;
      if (isNew) tell(buildAnnounce(base, now));
      else db.prepare('UPDATE ap_video_announced SET post_id = ? WHERE video_id = ?').run(now.post.id, id);
      if (edited) {
        const { '@context': context, ...object } = buildVideo(base, now);
        tell({ '@context': context, id: `${uri}#update-${stamp}`, type: 'Update', actor: me, to: object.to, cc: object.cc, object });
      }
    } else if (db.prepare('DELETE FROM ap_video_announced WHERE video_id = ? AND slug = ?').run(id, slug).changes) {
      tell({ '@context': AP_CONTEXT, id: `${uri}#delete-${stamp}`, type: 'Delete', actor: me, to: [PUBLIC], object: uri });
    }
  }
}
