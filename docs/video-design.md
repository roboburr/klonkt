# Video, shared by its audience: design for 2.1.0

Reference for shaer-3y5a. Backed by the prototype in `prototypes/video-zwerm`
(its README holds the measurements), tried on 23 Dec 2026 on an iPhone on 5G and
a laptop on Wi-Fi: connected directly over the internet, with only our own STUN,
and found each other again after the phone switched networks mid-video.

## Principles

1. **The file always plays.** One MP4 on the site's own server. Every step above
   that is optional and falls back to it, also halfway through a video.
2. **State lives in the page.** The service worker only carries bytes to
   `<video>`; it is the one part that cannot be done without it.
3. **Nobody connects until a second viewer is there.** Watching alone exposes
   your address to no one but the site.
4. **Only what everyone may read is ever shared.** The rule is `openbaarSql` in
   PostAccessService, not a new one. Never for wards, never on a ward's site, and
   never on Klonkt-PAP: no tracker, no STUN port, no switch.

## Fixed by the prototype

- WebTorrent, not HLS. PeerTube viewers share HLS segments under PeerTube's own
  swarm names, tied to its library version; joining that is not a goal.
- The media URL is the web seed. Pieces of 256 kB, larger for long videos.
- The server only offers what is needed within seconds, or what nobody has yet
  (the window). Without it one minute of watching costs the whole file.
- Tracker: in process, allow-list of info hashes. A swarm per item; delete the
  video and the swarm is gone. Our own (`VideoTracker.js`), speaking WebTorrent's
  protocol: `bittorrent-tracker` brings 79 packages and a compiled WebRTC module.
- A new viewer id per tracker connection, a label per peer. Without both, a
  viewer who changes networks never finds the others again.
- Own STUN on UDP. WebTorrent's defaults (Google, Twilio) are always overridden.
- `webtorrent` pinned to an exact version: the window uses its internals. A test
  must fail when an update changes them. Only its browser build is shipped
  (`assets/vendor`); `tools/video-meet.mjs` lets real browsers meet.

## Slices

1. **Video posts.** Upload in the web editor (today only Shaer can), resumable for
   large files; a queue that converts one video at a time to H.264 MP4 with
   faststart; poster; duration and size stored; a storage limit per site. Expiring
   signed links for video in paid posts. Useful without any of the rest.
2. **One doorman for WebSockets.** `/ws/views` and `/tracker`, everything else
   closed. The Origin check stays per door.
3. **Sharing.** Torrent per public video, tracker, STUN, the player, WebTorrent's
   part merged into `/sw.js`, CORS on public media, a notice and an off switch, a
   limit on what a visitor's browser keeps, and cleaning that up. Off until the
   owner turns it on (Admin, Media, Videos).
4. **Speaking PeerTube.** PeerTube wants a channel (Group) as the maker; a Person
   alone is refused. So every site has one, `<slug>.video`, that announces a `Video`
   object with the MP4 for each public video (`VideoChannel.js`). No torrent or
   tracker links: PeerTube's player ignores them, and its viewers never saw our
   notice about IP addresses. Not for wards, not on Klonkt-PAP. Theirs play here
   too: PeerTube keeps a fragmented MP4 per quality, which a plain `<video>` cannot
   seek in, so `RemoteVideo.js` puts the length and an index in front of it and
   passes the rest on. Safari gets the same bytes as an HLS playlist.
5. **Mirrors.** A befriended Klonkt keeps a copy and becomes an extra web seed.
   The only sharing that helps when viewers do not overlap in time.

## Not known yet

- Android, slow connections, seeking far ahead, files of several GB.
- More than three viewers at once.
- How many viewers sit behind networks that allow no direct connection. They get
  the file from the server; we do not relay.
