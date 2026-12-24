/**
 * Circle feed — the artists this site features (auto-boosts), sourced from
 * ActivityPub. Cards link to the source post. Available whenever the site
 * auto-boosts at least one account; otherwise next() -> postsRoutes.
 *   GET /cirkel
 */

import express from 'express';
import { renderPage } from '../middleware/render.js';
import { apEnabled } from '../services/SettingsService.js';
import ActivityPubService from '../services/ActivityPubService.js';
import { cirkelCard, isKlonkt, safeUrl } from '../services/cirkel-card.js';

const router = express.Router();

const CIRKEL_PAGE = 72; // matches FEED_PAGE in posts.js: divisible by 2/3/4

router.get('/cirkel', (req, res, next) => {
  const site = res.locals.site;
  if (!site || !apEnabled() || (ActivityPubService.autoBoostCount(site.slug) === 0 && ActivityPubService.boostedCount(site.slug) === 0)) return next();

  const append = req.query.append === '1';
  const offset = Math.max(0, parseInt(req.query.offset, 10) || 0);
  // Oude rijen zonder zichtbaarheid staan er niet op tot ze nagekeken zijn
  // (shaer-7jkp); de eerste keer dat de Cirkel gevraagd wordt, begint dat.
  ActivityPubService.recheckCirkelOnce(site.slug);
  const rows = ActivityPubService.getCirkelPosts(site.slug, CIRKEL_PAGE + 1, offset);
  const hasMore = rows.length > CIRKEL_PAGE;
  const posts = rows.slice(0, CIRKEL_PAGE).map(cirkelCard);

  const moreBase = res.locals.siteUrlBase || '';
  if (append) {
    return renderPage(req, res, 'partials/home-append', { posts, hasMore, nextOffset: offset + CIRKEL_PAGE, moreBase, morePath: '/cirkel' });
  }

  const sites = ActivityPubService.getCirkelMembers(site.slug)
    .map((s) => ({ name: s.name || 'Onbekend', url: safeUrl(s.url), avatar: safeUrl(s.icon), klonkt: isKlonkt(s.actor_uri) }));

  renderPage(req, res, 'pages/circle-feed', {
    pageTitle: 'Cirkel', bodyClass: 'on-cirkel', posts, sites,
    hasMore, nextOffset: offset + CIRKEL_PAGE, moreBase,
  });
});

export default router;
