import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import Database from 'better-sqlite3';

const publicAudience = 'https://www.w3.org/ns/activitystreams#Public';
const apType = 'application/activity+json';

function signedActivity(inbox, keyId, privateKey, activity) {
  const url = new URL(inbox);
  const body = JSON.stringify(activity);
  const date = new Date().toUTCString();
  const digest = 'SHA-256=' + createHash('sha256').update(body).digest('base64');
  const signed = `(request-target): post ${url.pathname}\nhost: ${url.host}\ndate: ${date}\ndigest: ${digest}`;
  const signature = sign('sha256', Buffer.from(signed), privateKey).toString('base64');
  return fetch(inbox, {
    method: 'POST', body,
    headers: {
      'Content-Type': apType, Date: date, Digest: digest,
      Signature: `keyId="${keyId}",headers="(request-target) host date digest",signature="${signature}"`,
    },
  });
}

test('PAP serves public Notes and media while the website is management-only', { timeout: 20000 }, async (t) => {
  const listener = net.createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  await new Promise((resolve) => listener.close(resolve));

  const root = await mkdtemp(path.join(os.tmpdir(), 'klonkt-pap-test-'));
  const database = path.join(root, 'db.sqlite');
  const base = `http://127.0.0.1:${port}`;
  const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
  const deliveries = [];
  const remotePostReads = [];
  let destinationAliases = [];
  const peer = http.createServer(async (req, res) => {
    if (req.method === 'GET' && req.url === '/actor') {
      res.setHeader('content-type', apType);
      res.end(JSON.stringify({
        id: peerActor, type: 'Person', preferredUsername: 'reader', inbox: peerInbox, alsoKnownAs: destinationAliases,
        publicKey: { id: peerKeyId, owner: peerActor, publicKeyPem: publicKey.export({ type: 'spki', format: 'pem' }) },
      }));
    } else if (req.method === 'GET' && req.url === '/post') {
      remotePostReads.push(req.headers.signature);
      res.setHeader('content-type', apType);
      res.end(JSON.stringify({ id: peerPost, type: 'Note', attributedTo: peerActor, to: [peerActor + '/followers'] }));
    } else if (req.method === 'POST' && req.url === '/inbox') {
      const body = [];
      for await (const chunk of req) body.push(chunk);
      deliveries.push({ activity: JSON.parse(Buffer.concat(body)), signature: req.headers.signature });
      res.writeHead(202).end();
    } else {
      res.writeHead(404).end();
    }
  }).listen(0, '127.0.0.1');
  await once(peer, 'listening');
  const peerHost = `127.0.0.1:${peer.address().port}`;
  const peerActor = `http://${peerHost}/actor`;
  const peerInbox = `http://${peerHost}/inbox`;
  const peerPost = `http://${peerHost}/post`;
  const peerKeyId = peerActor + '#main-key';
  const child = spawn(process.execPath, ['src/server-pap.js'], {
    env: {
      ...process.env,
      NODE_ENV: 'development',
      HOST: '127.0.0.1',
      PORT: String(port),
      PUBLIC_BASE_URL: base,
      KLONKT_SETUP_CODE: 'toets-instelcode',
      DOTENV_CONFIG_PATH: path.join(root, '.env.pap'),
      DATABASE_PATH: database,
      MEDIA_PATH: path.join(root, 'media'),
      AUDIO_PATH: path.join(root, 'audio'),
      AP_ALLOW_HOSTS: peerHost,
      // De bewaking streng (shaer-94pb, deel B): elke ondertekende GET in deze
      // toets moet een handelende gebruiker hebben, anders gaat hij onbetekend.
      KLONKT_SIGNER_GUARD: 'enforce',
    },
  });
  let log = '';
  child.stdout.on('data', (data) => { log += data; });
  child.stderr.on('data', (data) => { log += data; });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit');
      child.kill();
      await exited;
    }
    await new Promise((resolve) => peer.close(resolve));
    await rm(root, { recursive: true, force: true });
  });

  const request = (url, opts) => fetch(new URL(url, base), { redirect: 'manual', ...opts });
  const form = (url, fields, headers) => request(url, {
    method: 'POST', headers, body: new URLSearchParams(fields),
  });
  const send = (url, data, headers) => request(url, {
    method: 'POST', headers: { 'Content-Type': apType, ...headers }, body: JSON.stringify(data),
  });

  let home;
  for (let attempt = 0; attempt < 100; attempt++) {
    home = await request('/').catch(() => null);
    if (home || child.exitCode !== null) break;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  assert.equal(home?.headers.get('location'), '/auth/login', log);
  const setup = await request('/auth/register');
  assert.equal(setup.status, 200);
  assert.match(await setup.text(), /Klonkt-PAP/);

  const password = 'example-password';
  const register = await form('/auth/register', {
    username: 'admin', email: 'admin@example.test', password, siteName: 'Admin', setupCode: 'toets-instelcode',
  });
  const adminCookie = register.headers.get('set-cookie').split(';')[0];
  assert.match(adminCookie, /^pap\.sid=/);
  const admin = { Cookie: adminCookie };
  const emptyLogin = await (await request('/auth/login')).text();
  assert.match(emptyLogin, /<fieldset class="auth-fields">\s*<legend>/);
  assert.match(emptyLogin, /<label for="login-username">[\s\S]*?<input id="login-username"/);
  assert.match(emptyLogin, /<label for="login-password">[\s\S]*?<input id="login-password"/);
  assert.match(emptyLogin, /\.auth-form \.btn \{ justify-content: center/);
  assert.doesNotMatch(emptyLogin, /id="community-heading"/);
  const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLttAAAAABJRU5ErkJggg==', 'base64');
  const community = new FormData();
  community.set('graphic', new Blob([image], { type: 'image/png' }), 'community.png');
  community.set('graphicAlt', 'An illustration of a record');
  community.set('description', 'A community for <music> listeners.');
  community.set('rules', 'Credit artists.\n\nBe kind.');
  const saveCommunity = () => request('/admin/community', { method: 'POST', headers: admin, body: community });
  const savedCommunity = await saveCommunity();
  assert.equal(savedCommunity.status, 303);
  assert.equal(savedCommunity.headers.get('location'), '/admin/community?saved=1');
  const featuredLogin = await (await request('/auth/login')).text();
  assert.match(featuredLogin, /A community for &lt;music&gt; listeners\./);
  assert.match(featuredLogin, /<li>Credit artists\.<\/li>\s*<li>Be kind\.<\/li>/);
  const graphic = featuredLogin.match(/src="(\/media\/community\/[^"]+)" alt="An illustration of a record"/)?.[1];
  assert.ok(graphic);
  assert.deepEqual(Buffer.from(await (await request(graphic)).arrayBuffer()), image);
  const retryLogin = await form('/auth/login', { username: 'admin', password: 'bad-password', next: '/account' });
  assert.equal(retryLogin.status, 401);
  const retryHtml = await retryLogin.text();
  assert.match(retryHtml, /role="alert"/);
  assert.match(retryHtml, /id="community-heading"/);
  assert.match(retryHtml, /name="next" value="\/account"/);
  const malformed = new FormData();
  malformed.set('graphic', new Blob(['not an image'], { type: 'image/png' }), 'bad.png');
  assert.equal((await request('/admin/community', { method: 'POST', headers: admin, body: malformed })).status, 400);
  assert.equal((await request(graphic)).status, 200);
  assert.equal((await form('/admin/community', { removeGraphic: '1' }, admin)).status, 303);
  assert.equal((await request(graphic)).status, 404);
  assert.doesNotMatch(await (await request('/auth/login')).text(), /id="community-heading"/);
  const redirectUri = 'com.klonkt.shaer:/oauth';
  const client = await send('/oauth/register', { client_name: 'Shaer', redirect_uris: [redirectUri] }, {
    'Content-Type': 'application/json',
  });
  assert.equal(client.status, 201);
  const { client_id: clientId } = await client.json();
  const verifier = 'x'.repeat(43);
  const params = {
    client_id: clientId,
    redirect_uri: redirectUri,
    response_type: 'code',
    code_challenge_method: 'S256',
    code_challenge: createHash('sha256').update(verifier).digest('base64url'),
    scope: 'c2s',
    state: 'test',
  };
  const authorizationPath = '/oauth/authorize?' + new URLSearchParams(params);
  const loginRedirect = await request(authorizationPath);
  const loginPage = await request(loginRedirect.headers.get('location'));
  assert.match(await loginPage.text(), /Create an account/);
  const existingLogin = await form('/auth/login', { username: 'admin', password });
  const existingBrowser = { Cookie: existingLogin.headers.get('set-cookie').split(';')[0] };
  const existingConsent = await (await request(authorizationPath, { headers: existingBrowser })).text();
  assert.match(existingConsent, /name="site_slug" value="admin"/);
  const switchLink = existingConsent.match(/href="(\/auth\/login\?switch=1&amp;next=[^"]+)"/)?.[1]?.replaceAll('&amp;', '&');
  assert.ok(switchLink);
  const switchPage = await request(switchLink, { headers: existingBrowser });
  assert.equal(switchPage.status, 200);
  assert.match(await switchPage.text(), /id="login-username"/);
  const enrollmentLink = existingConsent.match(/href="(\/auth\/enroll\?next=[^"]+)"/)?.[1];
  assert.ok(enrollmentLink);
  const enrollmentPage = await request(enrollmentLink, { headers: existingBrowser });
  assert.equal(enrollmentPage.status, 200);
  assert.match(await enrollmentPage.text(), /@admin/);
  const duplicateEnrollment = await form('/auth/enroll', {
    username: 'admin', email: 'admin@example.test', password, next: authorizationPath,
  }, existingBrowser);
  assert.equal(duplicateEnrollment.status, 409);
  assert.equal(duplicateEnrollment.headers.get('location'), null);
  async function selected(name) {
    const directory = await (await request('/admin/accounts', { headers: admin })).text();
    const card = [...directory.matchAll(/class="pap-user-link" href="([^"]+)"[^>]*>\s*<strong>([^<]+)<\/strong>/g)].find(match => match[2] === name);
    assert.ok(card, name);
    return (await request(card[1], { headers: admin })).text();
  }
  const member = { username: 'alice', email: 'alice@example.test', password };
  const enrolled = await form('/auth/enroll', { ...member, next: authorizationPath }, existingBrowser);
  assert.equal(enrolled.status, 303);
  assert.equal(enrolled.headers.get('location'), authorizationPath);
  const alice = { Cookie: enrolled.headers.get('set-cookie').split(';')[0] };
  assert.notEqual(alice.Cookie, existingBrowser.Cookie);
  assert.equal((await request('/admin', { headers: existingBrowser })).status, 302);
  assert.equal((await form('/admin/accounts', member, admin)).status, 409);
  assert.equal((await request('/admin', { headers: alice })).status, 403);
  assert.match(await (await request('/account', { headers: alice })).text(), /Awaiting approval/);

  const fingerprint = await request('/.well-known/webfinger?' + new URLSearchParams({
    resource: `acct:alice@127.0.0.1:${port}`,
  }));
  assert.equal(fingerprint.status, 200);
  const { links } = await fingerprint.json();
  assert.ok(!links.some((link) => link.type === 'text/html'));
  const actorUrl = links.find((link) => link.rel === 'self').href;
  const remote = { Accept: apType };
  const actor = await (await request(actorUrl, { headers: remote })).json();
  assert.equal(actor.url[0].href, actor.id);
  assert.equal(actor.preferredUsername, 'alice');
  const follow = await signedActivity(actor.inbox, peerKeyId, privateKey, {
    id: peerActor + '#follow', type: 'Follow', actor: peerActor, object: actor.id,
  });
  assert.equal(follow.status, 202, log);
  const accountPage = await (await request('/account', { headers: alice })).text();
  assert.ok(accountPage.includes(peerActor + '#follow'));
  const approval = { id: peerActor + '#follow', decision: 'approve' };
  assert.equal((await form('/account/follow-requests', approval, admin)).status, 404);
  assert.equal((await form('/account/follow-requests', approval, alice)).status, 403);

  const consent = await request('/oauth/authorize?' + new URLSearchParams(params), { headers: alice });
  assert.equal(consent.status, 200);
  assert.match(await consent.text(), /name="site_slug" value="alice"/);
  const fixedAccountPath = authorizationPath + '&' + new URLSearchParams({ expected_actor: actor.id });
  const wrongAccount = await request(fixedAccountPath, { headers: admin });
  assert.equal(wrongAccount.status, 302);
  const fixedLogin = wrongAccount.headers.get('location');
  assert.match(fixedLogin, /^\/auth\/login\?switch=1&next=/);
  assert.doesNotMatch(await (await request(fixedLogin, { headers: admin })).text(), /\/auth\/enroll\?/);
  const resumedFixedLogin = await form('/auth/login', { username: 'alice', password, next: fixedAccountPath });
  assert.equal(resumedFixedLogin.headers.get('location'), fixedAccountPath);
  const fixedConsent = await request(fixedAccountPath, { headers: alice });
  assert.equal(fixedConsent.status, 200);
  const fixedConsentHtml = await fixedConsent.text();
  assert.match(fixedConsentHtml, /name="site_slug" value="alice"/);
  assert.ok(fixedConsentHtml.includes(`name="expected_actor" value="${actor.id}"`));
  assert.doesNotMatch(fixedConsentHtml, /\/auth\/enroll\?/);
  const grant = { ...params, site_slug: 'alice', decision: 'allow' };
  const oauthCallback = async (response) => {
    const target = (await response.text()).match(/href="(com\.klonkt\.shaer:[^"]+)"/)?.[1];
    assert.ok(target, 'the authorization page links back into Shaer');
    return new URL(target.replaceAll('&amp;', '&')).searchParams;
  };
  assert.equal((await oauthCallback(await form('/oauth/authorize', grant, admin))).get('error'), 'access_denied');
  assert.equal((await oauthCallback(await form('/oauth/authorize', { ...grant, site_slug: 'admin' }, alice))).get('error'), 'access_denied');
  assert.equal((await oauthCallback(await form('/oauth/authorize', {
    ...grant, site_slug: 'admin', expected_actor: actor.id,
  }, admin))).get('error'), 'access_denied');
  const authorize = async (slug, headers, extra = {}) => {
    const authorization = await form('/oauth/authorize', { ...grant, site_slug: slug, ...extra }, headers);
    const code = (await oauthCallback(authorization)).get('code');
    assert.ok(code);
    const tokenResult = await form('/oauth/token', {
      grant_type: 'authorization_code', client_id: clientId, code,
      redirect_uri: redirectUri, code_verifier: verifier,
    });
    assert.equal(tokenResult.status, 200);
    return tokenResult.json();
  };
  const granted = await authorize('alice', alice, { expected_actor: actor.id });
  assert.equal(granted.actor, actor.id);
  assert.equal(granted.account_status, 'pending');
  const auth = { Authorization: 'Bearer ' + granted.access_token };
  const pendingPost = await send(actor.outbox, { type: 'Note', content: 'Too early', to: [publicAudience] }, auth);
  assert.equal(pendingPost.status, 403);
  assert.equal((await pendingPost.json()).error, 'account_pending');
  assert.equal((await request(actor.endpoints.uploadMedia, { method: 'POST', headers: auth })).status, 403);
  assert.equal((await request(actor.outbox, { headers: auth })).status, 200);
  const adminGrant = await authorize('admin', admin);
  const adminAuth = { Authorization: 'Bearer ' + adminGrant.access_token };
  const adminOutbox = adminGrant.actor + '/outbox';
  const ownRequestsUrl = actor['shaer:followRequests'];
  assert.equal(ownRequestsUrl, actor.id + '/follow-requests');
  assert.equal((await request(ownRequestsUrl)).status, 403);
  assert.equal((await request(ownRequestsUrl, { headers: adminAuth })).status, 403);
  const ownRequests = async () => (await (await request(ownRequestsUrl, { headers: auth })).json()).orderedItems;
  assert.deepEqual((await ownRequests()).map(({ id, actor: follower, object }) => ({ id, follower, object })), [
    { id: approval.id, follower: peerActor, object: actor.id },
  ]);
  const reviewActivity = (type, object) => ({ type, object, 'shaer:ownerFollowRequest': true });
  const pendingFollowDecision = await send(actor.outbox, reviewActivity('Accept', approval.id), auth);
  assert.equal(pendingFollowDecision.status, 403);
  assert.equal((await pendingFollowDecision.json()).error, 'account_pending');
  assert.equal((await send(adminOutbox, reviewActivity('Accept', approval.id), adminAuth)).status, 404);
  const mismatchedOutbox = await send(adminOutbox, { type: 'Note', content: 'Wrong account', to: [publicAudience] }, auth);
  assert.equal(mismatchedOutbox.status, 403);
  assert.equal((await mismatchedOutbox.json()).error, 'wrong_site');
  const publicPost = await send(adminOutbox, { type: 'Note', content: 'Public on this instance', to: [publicAudience] }, adminAuth);
  const quietPost = await send(adminOutbox, { type: 'Note', content: 'Quiet public', to: [adminGrant.actor + '/followers'], cc: [publicAudience] }, adminAuth);
  const followersPost = await send(adminOutbox, { type: 'Note', content: 'Followers only', to: [adminGrant.actor + '/followers'] }, adminAuth);
  assert.deepEqual([publicPost.status, quietPost.status, followersPost.status], [201, 201, 201]);
  const intake = await request(actor.inbox, { headers: auth });
  assert.equal(intake.status, 200, log);
  const starter = await intake.json();
  assert.equal(starter['shaer:feedMode'], 'starter');
  assert.equal(starter['shaer:capabilities']['shaer:compose'], false);
  assert.equal(starter['shaer:capabilities']['shaer:following'], true);
  assert.deepEqual(new Set(starter.orderedItems.map(({ object }) => object.id)),
    new Set([publicPost.headers.get('location'), quietPost.headers.get('location')]));
  const firstPage = await (await request(actor.inbox + '?limit=1', { headers: auth })).json();
  assert.equal(firstPage.orderedItems.length, 1);
  const secondPage = await (await request(firstPage.next, { headers: auth })).json();
  assert.equal(secondPage.type, 'OrderedCollectionPage');
  assert.equal(secondPage.orderedItems.length, 1);
  assert.notEqual(firstPage.orderedItems[0].object.id, secondPage.orderedItems[0].object.id);
  const sendFollow = async (target = adminGrant.actor) => {
    const response = await send(actor.outbox, { type: 'Follow', object: target }, auth);
    assert.equal(response.status, 202, log);
    const follow = await response.json();
    assert.equal(follow.state, 'awaiting_recipient');
    return follow.id;
  };
  const retract = (id, target = adminGrant.actor) => ({
    type: 'Undo', 'shaer:retractFollowRequest': true, object: { id, type: 'Follow', actor: actor.id, object: target },
  });
  const sentUrl = actor['shaer:sentFollowRequests'];
  assert.equal(sentUrl, actor.id + '/sent-follow-requests');
  assert.equal((await request(sentUrl)).status, 403);
  assert.equal((await request(sentUrl, { headers: adminAuth })).status, 403);
  const sentItems = async () => (await (await request(sentUrl, { headers: auth })).json()).orderedItems;
  const recipientItems = async () => (await (await request(adminGrant.actor + '/follow-requests', { headers: adminAuth })).json()).orderedItems;
  const sentId = await sendFollow();
  assert.equal(await sendFollow(), sentId, 'herhaald volgen maakt geen tweede verzoek');
  assert.deepEqual((await sentItems()).map(({ id, actor, object }) => ({ id, actor, object })), [
    { id: sentId, actor: actor.id, object: adminGrant.actor },
  ]);
  const [sentItem] = await sentItems();
  assert.equal(sentItem['shaer:delivery'], 'sent');
  assert.ok(Math.abs(Date.now() - Date.parse(sentItem.published)) < 60_000, sentItem.published);
  assert.ok((await recipientItems()).some(({ id }) => id === sentId));
  assert.ok(!(await ownRequests()).some(({ id }) => id === sentId));
  const requesterPage = await (await request('/account', { headers: alice })).text();
  const sentSection = requesterPage.match(/<section[^>]*id="sent-follow-requests"[^>]*>([\s\S]*?)<\/section>/)?.[1];
  assert.match(sentSection, /\/account\/sent-follow-requests\/resend[\s\S]*\/account\/sent-follow-requests\/retract/);
  assert.equal((await form('/account/sent-follow-requests/resend', { actor_uri: adminGrant.actor }, admin)).status, 404);
  assert.equal((await form('/account/sent-follow-requests/resend', { actor_uri: adminGrant.actor }, alice)).status, 303);
  assert.ok(sentSection.includes(sentId));
  assert.doesNotMatch(sentSection, /value="(?:approve|reject)"/);
  assert.equal((await send(adminOutbox, retract(sentId), adminAuth)).status, 404);
  assert.equal((await send(actor.outbox, retract(sentId), auth)).status, 202);
  assert.deepEqual(await sentItems(), []);
  assert.ok(!(await recipientItems()).some(({ id }) => id === sentId));
  assert.equal((await form('/account/follow-requests', { id: sentId, decision: 'approve' }, admin)).status, 404);

  const webSentId = await sendFollow();
  const webRetract = { id: webSentId, actor_uri: adminGrant.actor };
  assert.equal((await form('/account/sent-follow-requests/retract', webRetract, admin)).status, 404);
  assert.equal((await form('/account/sent-follow-requests/retract', webRetract, alice)).status, 303);
  assert.deepEqual(await sentItems(), []);
  assert.ok(!(await recipientItems()).some(({ id }) => id === webSentId));

  const pendingFollowId = await sendFollow();
  assert.notEqual(pendingFollowId, webSentId);
  assert.equal((await send(actor.outbox, retract(webSentId), auth)).status, 404);
  assert.equal((await send(actor.outbox, { type: 'Announce', object: publicPost.headers.get('location') }, auth)).status, 403);
  assert.equal((await send(actor.outbox, { type: 'Flag', object: publicPost.headers.get('location') }, auth)).status, 403);
  const reviewFollow = await (await request('/account', { headers: admin })).text();
  assert.ok(reviewFollow.includes(`name="id" value="${pendingFollowId}"`), log);
  assert.match(reviewFollow, /value="approve"/);
  assert.equal((await request('/admin', { headers: admin })).headers.get('location'), '/admin/activity');
  const accounts = await selected('alice');
  const review = accounts.match(/action="(\/admin\/accounts\/[^"/]+\/review)"/)?.[1];
  assert.ok(review);
  assert.equal((await form(review, { status: 'approved' }, alice)).status, 403);
  const since = new URLSearchParams({ since: starter['shaer:cursor'], changes: '1', wait: '3' });
  const waiting = request(actor.inbox + '?' + since, { headers: auth });
  assert.equal((await form(review, { status: 'approved' }, admin)).status, 303);
  const transitioned = await (await waiting).json();
  assert.equal(transitioned.type, 'OrderedCollection');
  assert.equal(transitioned['shaer:feedMode'], undefined);
  assert.equal(transitioned['shaer:capabilities']['shaer:compose'], true);
  assert.deepEqual(transitioned.orderedItems, []);
  assert.equal((await form('/account/follow-requests', { id: pendingFollowId, decision: 'approve' }, admin)).status, 303);
  const afterFollow = await send(adminOutbox, { type: 'Note', content: 'From a followed Actor', to: [publicAudience] }, adminAuth);
  assert.equal(afterFollow.status, 201);
  const followedUrl = afterFollow.headers.get('location');
  let personal;
  for (let attempt = 0; attempt < 30; attempt++) {
    personal = await (await request(actor.inbox, { headers: auth })).json();
    if (personal.orderedItems.some(({ object }) => object.id === followedUrl)) break;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  assert.ok(personal.orderedItems.some(({ object }) => object.id === followedUrl), log);
  assert.deepEqual(await sentItems(), []);
  assert.equal((await send(actor.outbox, retract(pendingFollowId), auth)).status, 404);
  const remoteSentId = await sendFollow(peerActor);
  assert.equal((await send(actor.outbox, retract(remoteSentId, peerActor), auth)).status, 202);
  await waitForDelivery('Undo', remoteSentId);
  const withdrawal = deliveries.find(({ activity }) => activity.type === 'Undo' && activity.object.id === remoteSentId);
  assert.equal(withdrawal.activity.object.object, peerActor);
  assert.match(withdrawal.signature, /signature="/);
  assert.equal((await send(actor.outbox, reviewActivity('Reject', approval.id), auth)).status, 202);
  await waitForDelivery('Reject', approval.id);
  assert.deepEqual(await ownRequests(), []);
  const acceptId = peerActor + '#follow-again';
  assert.equal((await signedActivity(actor.inbox, peerKeyId, privateKey, {
    id: acceptId, type: 'Follow', actor: peerActor, object: actor.id,
  })).status, 202);
  const paginatedRequests = await (await request(ownRequestsUrl + '?page=1', { headers: auth })).json();
  assert.equal(paginatedRequests.type, 'OrderedCollectionPage');
  assert.equal(paginatedRequests.orderedItems[0].id, acceptId);
  assert.equal((await send(actor.outbox, reviewActivity('Accept', acceptId), auth)).status, 202);
  await waitForDelivery('Accept', acceptId);
  assert.deepEqual(await ownRequests(), []);
  assert.equal((await send(actor.outbox, reviewActivity('Accept', acceptId), auth)).status, 404);
  const followers = await (await request(actor.followers, { headers: auth })).json();
  assert.ok(followers.orderedItems.includes(peerActor));
  const actorAccountPage = await (await request('/account', { headers: alice })).text();
  assert.match(actorAccountPage, /ActivityPub Actor/);
  assert.match(actorAccountPage, /Migration/);
  assert.equal((await form('/account/actor/settings', {
    aliases: 'https://old.example/users/alice', approve_followers: '1',
  }, alice)).status, 303);
  assert.deepEqual((await (await request(actor.id, { headers: remote })).json()).alsoKnownAs, ['https://old.example/users/alice']);

  const upload = new FormData();
  upload.set('file', new Blob([image], { type: 'image/png' }), 'picture.png');
  const uploaded = await request(actor.endpoints.uploadMedia, { method: 'POST', headers: auth, body: upload });
  assert.equal(uploaded.status, 201);
  const attachment = await uploaded.json();
  assert.match(attachment.url, /[0-9a-f-]{36}\.png$/);

  // Een foto met zijn plek erin komt zonder die plek onder /media (shaer-5la3).
  const placed = Buffer.from('/9j/4QBkaHR0cDovL25zLmFkb2JlLmNvbS94YXAvMS4wLwA8eDp4bXBtZXRhPjxyZGY6RGVzY3JpcHRpb24gZXhpZjpHUFNMYXRpdHVkZT0iNTIuMzc4MU4iLz48L3g6eG1wbWV0YT7/4AAQSkZJRgABAgAAAQABAAD/2wBDAAgEBAQEBAUFBQUFBQYGBgYGBgYGBgYGBgYHBwcICAgHBwcGBgcHCAgICAkJCQgICAgJCQoKCgwMCwsODg4RERT/xABLAAEBAAAAAAAAAAAAAAAAAAAABwEBAAAAAAAAAAAAAAAAAAAAABABAAAAAAAAAAAAAAAAAAAAABEBAAAAAAAAAAAAAAAAAAAAAP/AABEIAAgACAMBIgACEQADEQD/2gAMAwEAAhEDEQA/AL+AD//Z', 'base64');
  assert.ok(placed.includes('52.3781'));
  const photoUpload = new FormData();
  photoUpload.set('file', new Blob([placed], { type: 'image/jpeg' }), 'beach.jpg');
  const photoUploaded = await request(actor.endpoints.uploadMedia, { method: 'POST', headers: auth, body: photoUpload });
  assert.equal(photoUploaded.status, 201);
  const stored = Buffer.from(await (await request((await photoUploaded.json()).url)).arrayBuffer());
  assert.ok(stored.length > 100 && !stored.includes('52.3781') && !stored.includes('xap/1.0'), 'the place stays out of /media');
  const unreadable = new FormData();
  unreadable.set('file', new Blob([Buffer.from('not a photo')], { type: 'image/jpeg' }), 'broken.jpg');
  assert.equal((await request(actor.endpoints.uploadMedia, { method: 'POST', headers: auth, body: unreadable })).status, 422);

  const published = await send(actor.outbox, {
    type: 'Create', object: {
      type: 'Note', to: [publicAudience], content: '<p>Hello federation</p>',
      attachment: [{ type: 'Image', ...attachment }],
    },
  }, auth);
  assert.equal(published.status, 201);
  const noteUrl = published.headers.get('location');
  const note = await (await request(noteUrl, { headers: remote })).json();
  assert.equal(note.id, noteUrl);
  assert.equal(note.url, note.id);
  assert.ok(note.to.includes(publicAudience));
  assert.match(note.content, /Hello federation/);
  let delivery;
  for (let attempt = 0; attempt < 50; attempt++) {
    delivery = deliveries.find(({ activity }) => activity.type === 'Create' && activity.object.id === noteUrl);
    if (delivery) break;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  assert.ok(delivery, log);
  assert.match(delivery.signature, /signature="/);
  assert.equal(delivery.activity.object.attachment[0].url, note.attachment[0].url);
  const media = await request(delivery.activity.object.attachment[0].url);
  assert.equal(media.status, 200);
  assert.equal(media.headers.get('content-type'), 'image/png');
  assert.deepEqual(Buffer.from(await media.arrayBuffer()), image);
  const outbox = await (await request(actor.outbox + '?page=1', { headers: remote })).json();
  assert.ok(outbox.orderedItems.some((item) => item.object?.id === note.id));
  const privatePost = await send(actor.outbox, {
    type: 'Note', to: [actor.followers], content: '<p>Followers only</p>',
  }, auth);
  assert.equal(privatePost.status, 201);
  assert.equal((await request(privatePost.headers.get('location'), { headers: remote })).status, 404);

  const webPost = '/n-' + note.id.split('/').pop().slice(0, 8);
  for (const url of [webPost, '/feed.xml', '/timeline', '/search', '/sw.js', '/user/alice', '/admin/posts', actorUrl + '/follow']) {
    assert.equal((await request(url, { headers: { ...admin, Accept: 'text/html' } })).status, 404, url);
  }

  const report = await signedActivity(actor.inbox, peerKeyId, privateKey, {
    id: peerActor + '#report', type: 'Flag', actor: peerActor,
    object: [noteUrl], content: 'Please review this post.',
  });
  assert.equal(report.status, 202, log);
  const dashboard = await (await request('/admin/reports', { headers: admin })).text();
  assert.match(dashboard, /Please review this post\./);
  assert.ok(dashboard.includes(noteUrl));
  assert.match(dashboard, /Hello federation/);
  assert.match(dashboard, /<img[^>]+reply-media/);
  assert.equal((await form('/admin/reports/1/review', { seen: '1' }, alice)).status, 403);

  const accountOnlyFlag = await signedActivity(actor.inbox, peerKeyId, privateKey, {
    id: peerActor + '#actor-report', type: 'Flag', actor: peerActor,
    object: [actor.id], content: 'Account-only report.',
  });
  assert.equal(accountOnlyFlag.status, 202);
  assert.match(await (await request('/admin/reports', { headers: admin })).text(), /Account-only report/);

  const flag = (object, content) => ({ type: 'Flag', object, content, actor: peerActor, to: [publicAudience] });
  assert.equal((await send(adminOutbox, flag(noteUrl))).status, 401);
  assert.equal((await send(actor.outbox, flag(noteUrl), auth)).status, 403);
  assert.equal((await send(adminOutbox, flag(privatePost.headers.get('location')), adminAuth)).status, 404);
  assert.equal((await send(adminOutbox, flag('file:///etc/passwd'), adminAuth)).status, 400);
  const localFlag = await send(adminOutbox, flag(noteUrl, 'Review &lt;this&gt;<br>please.<script>ignore</script>'), adminAuth);
  assert.equal(localFlag.status, 202, log);
  const localReport = new Database(database, { readonly: true });
  try {
    const row = localReport.prepare('SELECT * FROM ap_reports WHERE id = 3').get();
    assert.equal(row.slug, 'alice');
    assert.equal(row.actor_uri, adminGrant.actor);
    assert.equal(row.content, 'Review <this> please.');
    assert.deepEqual(JSON.parse(row.objects), [actor.id, noteUrl]);
  } finally {
    localReport.close();
  }
  assert.ok(!deliveries.some(({ activity }) => activity.type === 'Flag'));
  assert.match(await (await request('/admin/reports', { headers: admin })).text(), /Review &lt;this&gt; please\./);
  const remoteFlag = await send(adminOutbox, flag(peerPost, 'Review &amp; follow up'), adminAuth);
  assert.equal(remoteFlag.status, 202, log);
  assert.match(remotePostReads[0], /keyId="[^"]+\/ap\/users\/admin#main-key"/);
  const sentFlag = deliveries.find(({ activity }) => activity.type === 'Flag');
  assert.match(sentFlag.signature, /signature="/);
  assert.equal(sentFlag.activity.actor, adminGrant.actor);
  assert.deepEqual(sentFlag.activity.object, [peerActor, peerPost]);
  assert.deepEqual(sentFlag.activity.to, [peerActor]);
  assert.equal(sentFlag.activity.content, 'Review &amp; follow up');

  const modAccount = { username: 'mod', email: 'mod@example.test', password };
  assert.equal((await form('/admin/accounts', modAccount, admin)).status, 303);
  const pending = await selected('mod');
  const modId = pending.match(/action="\/admin\/accounts\/([^"/]+)\/review"/)?.[1];
  assert.ok(modId);
  const roleUrl = `/admin/users/${modId}/moderator`;
  assert.equal((await form(roleUrl, { moderator: '1' }, admin)).status, 404);
  const modSuspension = `/admin/users/${modId}/suspension`;
  assert.equal((await form(modSuspension, { action: 'suspend' }, admin)).status, 303);
  assert.equal((await form(`/admin/accounts/${modId}/review`, { status: 'approved' }, admin)).status, 404);
  assert.equal((await request('/ap/users/mod', { headers: remote })).status, 404);
  assert.equal((await form(modSuspension, { action: 'restore' }, admin)).status, 303);
  assert.match(await selected('mod'), /mod@example\.test/);
  assert.equal((await form(`/admin/accounts/${modId}/review`, { status: 'approved' }, admin)).status, 303);
  const modSignIn = await form('/auth/login', { username: 'mod', password });
  const moderator = { Cookie: modSignIn.headers.get('set-cookie').split(';')[0] };
  assert.equal((await request('/admin/reports', { headers: moderator })).status, 403);
  assert.equal((await form(roleUrl, { moderator: '1' }, admin)).status, 303);
  assert.equal((await request('/admin', { headers: moderator })).headers.get('location'), '/admin/reports');
  const queue = await request('/admin/reports', { headers: moderator });
  assert.equal(queue.status, 200);
  assert.equal(queue.headers.get('cache-control'), 'no-store');
  const queueHtml = await queue.text();
  assert.match(queueHtml, /id="pcms-chrome"/);
  assert.match(queueHtml, /class="masthead"/);
  assert.match(queueHtml, /id="pcms-main"/);
  assert.match(queueHtml, /id="theme-toggle"/);
  assert.doesNotMatch(queueHtml, /href="\/(?:archive|news|notifications|posts\/new|changelog|manifest\.webmanifest)"|src="\/assets\/js\/htmx\.min\.js"/);
  assert.match(queueHtml, /Please review this post/);
  assert.doesNotMatch(queueHtml, /Account-only report|Account review queue|User list|Audit log|Storage management/);
  assert.doesNotMatch(queueHtml, /pap-account-drawer|Instance menu|mod@example\.test/);
  assert.equal((await request('/admin/reports?account=' + modId, { headers: moderator })).status, 403);
  assert.equal((await request('/admin/reports?status=invalid', { headers: moderator })).status, 400);
  const modPosts = await (await request('/admin/reports?account=' + modId, { headers: admin })).text();
  assert.match(modPosts, /<h2>mod<\/h2>/);
  assert.match(modPosts, /No reports\./);
  for (const tab of ['activity', 'accounts', 'users', 'audit', 'storage', 'community', 'stats', 'updates', 'manual']) {
    assert.equal((await request(`/admin/${tab}`, { headers: admin })).status, 200, tab);
    assert.equal((await request(`/admin/${tab}`, { headers: moderator })).status, 403, tab);
  }
  assert.equal((await form(roleUrl, { moderator: '0' }, moderator)).status, 403);
  assert.equal((await form('/admin/accounts', modAccount, moderator)).status, 403);
  assert.equal((await request('/admin/community', { method: 'POST', headers: moderator, body: community })).status, 403);
  assert.equal((await form('/admin/reports/2/review', { seen: '1' }, moderator)).status, 404);

  const aliceSuspension = review.replace('/accounts/', '/users/').replace('/review', '/suspension');
  const adminFollowers = async () => (await (await request(adminGrant.actor + '/followers', { headers: adminAuth })).json()).orderedItems;
  assert.ok((await adminFollowers()).includes(actor.id));
  assert.match(await selected('alice'), /aria-label="Suspend alice"/);
  assert.equal((await form(aliceSuspension, { action: 'suspend' }, moderator)).status, 403);
  assert.equal((await form(aliceSuspension, { action: 'anything' }, admin)).status, 400);
  const lookup = new Database(database, { readonly: true });
  const adminId = lookup.prepare("SELECT id FROM users WHERE username = 'admin'").get().id;
  lookup.close();
  assert.equal((await form(`/admin/users/${adminId}/suspension`, { action: 'suspend' }, admin)).status, 403);

  const adminFollow = await send(adminOutbox, { type: 'Follow', object: actor.id }, adminAuth);
  assert.equal(adminFollow.status, 202);
  assert.equal((await send(actor.outbox, reviewActivity('Accept', (await adminFollow.json()).id), auth)).status, 202);
  const fixturePost = await send(actor.outbox, { type: 'Note', to: [publicAudience], content: 'Suspension test post' }, auth);
  assert.equal(fixturePost.status, 201);
  const fixtureNote = fixturePost.headers.get('location');
  const adminInbox = adminGrant.actor + '/inbox';
  const readAdminFeed = async (query = '') => (await (await request(adminInbox + query, { headers: adminAuth })).json());
  const includesFixture = (feed) => feed.orderedItems.some(({ object }) => object.id === fixtureNote);
  let beforeSuspension;
  for (let attempt = 0; attempt < 30; attempt++) {
    beforeSuspension = await readAdminFeed();
    if (includesFixture(beforeSuspension)) break;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  assert.ok(includesFixture(beforeSuspension), log);
  const deltaFrom = (feed) => '?' + new URLSearchParams({ since: feed['shaer:cursor'], changes: '1' });
  const unusedCode = (await oauthCallback(await form('/oauth/authorize', grant, alice))).get('code');
  assert.ok(unusedCode);

  assert.equal((await form(aliceSuspension, { action: 'suspend' }, admin)).status, 303);
  assert.match(await selected('alice'), /aria-label="Restore alice"/);
  assert.equal((await request('/account', { headers: alice })).status, 302);
  const suspendedLogin = await form('/auth/login', { username: 'alice', password });
  assert.equal(suspendedLogin.status, 403);
  assert.match(await suspendedLogin.text(), /account is suspended/i);
  for (const url of [actor.id, actor.outbox, actor.followers, actor.inbox, noteUrl, noteUrl + '/replies', attachment.url,
    `/media/thumb/128/${attachment.url.slice('/media/'.length)}`, '/.well-known/webfinger?' + new URLSearchParams({ resource: `acct:alice@127.0.0.1:${port}` })]) {
    assert.equal((await request(url, { headers: remote })).status, 404, url);
  }
  const blockedWrite = await send(actor.outbox, { type: 'Note', to: [publicAudience], content: 'Cannot be published' }, auth);
  assert.equal(blockedWrite.status, 403);
  assert.equal((await blockedWrite.json()).error, 'account_suspended');
  assert.equal((await request(actor.inbox, { headers: auth })).status, 403);
  assert.equal((await request(actor.endpoints.uploadMedia, { method: 'POST', headers: auth })).status, 403);
  assert.equal((await signedActivity(actor.inbox, peerKeyId, privateKey, {
    id: peerActor + '#follow-suspended', type: 'Follow', actor: peerActor, object: actor.id,
  })).status, 404);
  assert.equal((await signedActivity(base + '/ap/inbox', peerKeyId, privateKey, {
    id: peerActor + '#shared-follow-suspended', type: 'Follow', actor: peerActor, object: actor.id,
  })).status, 404);
  assert.ok(!(await adminFollowers()).includes(actor.id));
  const duringSuspension = await readAdminFeed(deltaFrom(beforeSuspension));
  assert.equal(duringSuspension.type, 'OrderedCollection');
  assert.ok(!includesFixture(duringSuspension));

  assert.equal((await form(aliceSuspension, { action: 'restore' }, admin)).status, 303);
  assert.equal((await request(actor.id, { headers: remote })).status, 200);
  assert.equal((await request(noteUrl, { headers: remote })).status, 200);
  assert.equal((await request(attachment.url)).status, 200);
  assert.equal((await request(actor.inbox, { headers: auth })).status, 200);
  const staleToken = await form('/oauth/token', {
    grant_type: 'authorization_code', client_id: clientId, code: unusedCode, redirect_uri: redirectUri, code_verifier: verifier,
  });
  assert.equal(staleToken.status, 400);
  assert.equal((await staleToken.json()).error, 'invalid_grant');
  assert.ok((await adminFollowers()).includes(actor.id));
  assert.ok(includesFixture(await readAdminFeed(deltaFrom(duringSuspension))));
  const restoredLogin = await form('/auth/login', { username: 'alice', password });
  assert.equal(restoredLogin.status, 302);
  alice.Cookie = restoredLogin.headers.get('set-cookie').split(';')[0];

  const cacheDir = path.join(root, 'media', '.thumbs');
  await mkdir(cacheDir, { recursive: true });
  await writeFile(path.join(cacheDir, 'generated.webp'), 'thumbnail');
  assert.equal((await form('/admin/storage/thumbnails/clear', {}, moderator)).status, 403);
  assert.equal((await form('/admin/storage/thumbnails/clear', {}, admin)).status, 303);
  await assert.rejects(readFile(path.join(cacheDir, 'generated.webp')), { code: 'ENOENT' });
  assert.equal((await request(attachment.url)).status, 200);

  const actionUrl = '/admin/reports/1/posts/' + noteUrl.split('/').pop();
  const unflagged = '/admin/reports/1/posts/' + privatePost.headers.get('location').split('/').pop();
  assert.equal((await form(unflagged, { action: 'hide' }, moderator)).status, 404);
  assert.equal((await form(actionUrl, { action: 'warning', warning: 'Flashing images' }, moderator)).status, 303);
  const warned = await (await request(noteUrl, { headers: remote })).json();
  assert.equal(warned.sensitive, true);
  assert.equal(warned.summary, 'Flashing images');
  await waitForDelivery('Update', noteUrl);
  assert.equal((await form(actionUrl, { action: 'hide' }, moderator)).status, 303);
  assert.equal((await request(noteUrl, { headers: remote })).status, 404);
  const hiddenOutbox = await (await request(actor.outbox + '?page=1', { headers: remote })).json();
  assert.ok(!hiddenOutbox.orderedItems.some((item) => item.object?.id === noteUrl));
  await waitForDelivery('Delete', noteUrl);
  assert.match(await (await request('/admin/reports', { headers: moderator })).text(), /Post hidden by mod/);
  assert.equal((await form(actionUrl, { action: 'delete' }, moderator)).status, 400);
  assert.equal((await form(actionUrl, { action: 'delete', confirm: '1' }, moderator)).status, 303);
  assert.equal((await form('/admin/reports/1/review', { seen: '1' }, moderator)).status, 303);
  assert.equal((await form('/admin/reports/1/review', { seen: '1' }, moderator)).status, 303);
  const reviewed = await (await request('/admin/reports', { headers: moderator })).text();
  assert.match(reviewed, /value="0"[^>]*>Reopen/);
  assert.match(reviewed, /Post deleted by mod/);
  assert.doesNotMatch(reviewed, /Hello federation/);
  assert.equal((await form('/admin/reports/1/review', { seen: '0' }, moderator)).status, 303);
  assert.equal((await form(roleUrl, { moderator: '0' }, admin)).status, 303);
  assert.equal((await request('/admin/reports', { headers: moderator })).status, 403);

  assert.equal((await form('/admin/accounts', { username: 'declined', email: 'declined@example.test', password }, admin)).status, 303);
  const declinedPage = await selected('declined');
  const declineUrl = declinedPage.match(/action="(\/admin\/accounts\/[^"/]+\/review)"/)?.[1];
  assert.ok(declineUrl);
  assert.equal((await form(declineUrl, { status: 'rejected' }, admin)).status, 303);

  assert.equal((await request('/admin/audit')).status, 302);
  assert.equal((await request('/admin/audit', { headers: alice })).status, 403);
  assert.equal((await request('/admin/audit?category=incorrect', { headers: admin })).status, 400);
  assert.equal((await request('/admin/audit?before=-1', { headers: admin })).status, 400);
  const auditPage = await request('/admin/audit', { headers: admin });
  assert.equal(auditPage.status, 200);
  assert.equal(auditPage.headers.get('cache-control'), 'no-store');
  const auditHtml = await auditPage.text();
  for (const action of ['Account enrolled', 'Account created', 'Account approved', 'Account rejected', 'Account suspended', 'Account restored',
    'Post moderator access granted', 'Post moderator access revoked', 'Report marked reviewed', 'Report reopened',
    'Content warning applied', 'Post hidden', 'Post deleted']) {
    assert.ok(auditHtml.includes(action), action);
  }
  assert.match(auditHtml, /Post deleted<\/strong>\s*<span[^>]*>· By mod/);
  assert.match(auditHtml, /Account suspended<\/strong>\s*<span[^>]*>· By admin/);
  assert.equal(auditHtml.match(/Report marked reviewed<\/strong>/g).length, 1);
  const auditResults = auditHtml.match(/<section class="pap-results"[^>]*>([\s\S]*?)<\/section>/)[1];
  assert.doesNotMatch(auditResults, /Hello federation|Flashing images|@example\.test/);
  assert.ok(!auditHtml.includes(password));
  const accountAudit = await (await request('/admin/audit?category=account', { headers: admin })).text();
  assert.match(accountAudit, /Account suspended/);
  assert.doesNotMatch(accountAudit, /Post deleted<\/strong>/);
  const moderationAudit = await (await request('/admin/audit?category=moderation', { headers: admin })).text();
  assert.match(moderationAudit, /Post deleted<\/strong>/);
  assert.doesNotMatch(moderationAudit, /Account suspended<\/strong>/);

  async function waitForDelivery(type, id) {
    for (let attempt = 0; attempt < 50; attempt++) {
      if (deliveries.some(({ activity }) => activity.type === type && activity.object.id === id)) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.fail(`${type} was not delivered for ${id}\n${log}`);
  }

  const move = { target: peerActor, confirm: '1' };
  const refused = await form('/account/actor/move', move, alice);
  assert.match(new URL(refused.headers.get('location'), base).searchParams.get('error'), /alias/);
  destinationAliases = [actor.id];
  const moved = await form('/account/actor/move', move, alice);
  assert.equal(new URL(moved.headers.get('location'), base).searchParams.get('success'), 'Account move announced.');
  assert.equal((await (await request(actor.id, { headers: remote })).json()).movedTo, peerActor);
  assert.ok(deliveries.some(({ activity }) => activity.type === 'Move' && activity.target === peerActor));

  const inbox = await (await request(actor.inbox, { headers: auth })).json();
  const waitingInbox = request(actor.inbox + '?' + new URLSearchParams({ since: inbox['shaer:cursor'], changes: '1', wait: '1' }), { headers: auth });
  const tokenHash = createHash('sha256').update(granted.access_token).digest('base64url');
  const revoked = await form('/account/oauth/revoke', { token_hash: tokenHash }, alice);
  assert.equal(revoked.status, 302);
  assert.ok(new URL(revoked.headers.get('location'), base).searchParams.has('success'));
  for (const response of [await waitingInbox, await request(actor.id, { headers: auth })]) {
    assert.equal(response.status, 401);
    assert.equal(response.headers.get('www-authenticate'), 'Bearer error="invalid_token"');
    assert.deepEqual(await response.json(), { error: 'invalid_token' });
  }
  assert.equal((await request(actor.id, { headers: remote })).status, 200);
  assert.equal((await request(actor.inbox)).status, 403);
});
