# Changelog — Klonkt

All notable changes to Klonkt. Newest at the top.
Versions follow [SemVer](https://semver.org/).

## [Unreleased]

## [2.2.1] · 2026-12-24

### Added
- **Take your player with you.** With your player open, follow a link to another Klonkt
  from your Circle, News or Following. The play and queue buttons there then control
  your own player. The page says so, and "Listen here" plays it there instead. The other
  site only learns the title of music you started there, and its server is not involved.
  It ends when you close your player.

### Fixed
- **From the player to the post.** For a track on an album or mixtape, the player now
  finds its post too when you started it on the front page.

## [2.2.0] · 2026-12-24

### Added
- **Your player is a room.** Open the player window in one browser and it becomes the
  place where the sound comes from. In every other browser where you are signed in, on
  your phone too, the play buttons then control that player. "Listen here" moves the
  music to where you are, at the same second. Only your own Klonkt passes the messages
  on, and it does not keep what you play.
- **A real queue.** Next to each track, album and mixtape is a button to add it to the
  queue. It plays after the current track, or first if you ask. You can take tracks out
  again, and what you added stays when you start something else.
- **The player remembers where you were.** Close your Klonkt and open it again within
  a day: the same track is ready at the same second, and one click plays it.
- **One player across all your windows.** With your Klonkt open in several windows or
  tabs, each shows what is playing and can pause, skip and seek. Only one makes
  sound. Close that one and the music goes on in another.
- **The player in its own window.** The button next to the volume opens a small window
  with just the player. Whatever you start on a page plays there. Closing it stops
  the music.
- **Continue on your own Klonkt.** Listening on someone else's Klonkt, you can carry on
  in your own player at the same second. Other sites can offer the same with a link,
  see `docs/player-handover.md`.

### Fixed
- **Next started halfway.** If the browser held back the music after a page load and you
  pressed next, the next track began where the previous one had been.

## [2.1.4] · 2026-12-24

### Added
- **Your app can send a follow request again.** Apps such as Shaer see when each sent
  request went out and whether it arrived, and can send it once more, like the
  button on Connect.

## [2.1.3] · 2026-12-24

### Added
- **PeerTube videos in your News.** Follow a PeerTube channel or account and its new
  videos appear there, with their picture and length, and play in Klonkt's own
  player. The last ones come along when you follow. Your server fetches the video, so
  PeerTube does not see who is watching. Live broadcasts still open in PeerTube's
  player. For a ward this goes through the guardians' video gate.

## [2.1.2] · 2026-12-24

### Added
- **Viewers can pass public videos on to each other.** When several people watch
  the same video, their browsers share pieces of it and your server has less to
  send. Off by default: turn it on under Admin, Media, Videos. The page tells
  viewers that others can find their IP address, with a button to stop taking
  part. Paid posts, posts for fans or friends and ward sites never take part. For
  viewers on different networks, open UDP port 3478 (see `.env.example`).
- **Your app can show what others did.** Likes and boosts of your posts, replies,
  new followers and the results of polls (yours, and those you voted in) are now
  one private list for apps such as Shaer, with the post attached so the app can
  jump to it. Only you can read it.
- **Send a follow request again.** Each sent request on Connect shows when it was
  sent and has a button to send it once more; Featured stays as it was. If their
  server did not accept it for five days, it says so.
- **People on PeerTube can watch and follow your videos.** Every site has a video
  channel there, `@yourname.video@yourdomain`; the address is under Admin, Media,
  Videos. New public videos arrive by themselves, and likes and comments made on
  PeerTube appear under your post. Pasting the link of a post in PeerTube's search
  works too. Paid posts, posts for fans or friends, unlisted posts and ward sites
  are never in it.

### Fixed
- **Notices with a video follow the reader's language.** That a video is still
  being prepared, or could not be converted, was always said in Dutch.
- **You can turn Featured on or off for a follow that is still pending.** The
  checkbox was gone there, while those posts did show in your Circle.
- **A follow no longer stays pending after the account accepted it.** If Klonkt
  missed the answer, the next post they deliver to you counts as the answer.
- **Line drawings stay sharp.** A PNG with hard lines, such as a logo or a drawing,
  was compressed twice and turned blurry. It now keeps every line, also when made
  smaller; photos stay as small as they were. Images uploaded earlier need to be
  uploaded once more.

## [2.1.1] · 2026-12-23

### Added
- **Messages: an emoji picker**, in the reply editor and next to the chat field.
  After waving or a quick reply, a notice at the bottom says whether it was sent.

### Changed
- **Long conversations on the dashboard show their newest messages.** "Load
  more" at the top brings back the rest; unread messages always show, and search
  still finds the whole conversation. The Messages page shows everything, as
  before.
- An open chat stays at the newest message while it grows, until you scroll up.
  The chat itself looks calmer.
- The label of a mixtape shows only text, no cover.

### Fixed
- Pages such as `/auth/login`, `/search` and the admin know their full address.
  The login page told search engines it lived at `/login`, which does not exist,
  and switching language there led to that same dead end.
- The second loading spinner is gone, and switching pages takes less work.

## [2.1.0] · 2026-12-23

### Added
- **Put your own video in a post.** Choose Video in the editor and drop a file
  from your phone or computer. Klonkt converts it to something every browser and
  app plays, HDR from a phone included, and removes where it was filmed. You can
  save right away: the post goes live by itself once the video is ready. When
  the connection drops, the upload continues where it stopped.
- A video in a paid post is only there for who may read the post. Its link stops
  working within a day.
- Admin → Media → Videos shows how much room your videos take. The limits are
  `VIDEO_MAX_MB` (2 GB per video) and `VIDEO_SITE_MB` (5 GB per site), and
  Klonkt always leaves 1 GB free on the disk. Videos live in a `video` folder
  next to your media: include it in your backups.

## [2.0.16] · 2026-12-23

### Security
- **A scheduled post now follows the same rules as one you publish right away.**
  When its time came, a paid post was sent to followers with its full text
  instead of the teaser, a quiet post went out as a loud one, and hashtags were
  left off.
- **Editing a post no longer opens it when a Patreon connection has lapsed.**
  Without a valid connection the editor hides "paid", "fans only" and
  "schedule", and saving then read them as switched off: fixing a typo made a
  paid post free and public. Such a post now keeps what it had.

## [2.0.15] · 2026-12-23

### Security
- **A post for specific people stays out of the public outbox, also after an
  edit on the web.** Opening such a post from Shaer in the web editor and
  unticking "fans only" closed nothing on the page, but did put its text in the
  public ActivityPub outbox. The outbox now follows the same rule as every
  other public list, and the editor can no longer widen such a post.

## [2.0.14] · 2026-12-23

### Security
- **A new Klonkt belongs to whoever runs the server, not to whoever finds it
  first.** The first person to fill in `/auth/register` became the owner, and
  bots watch for new sites: several were claimed that way before their owner
  got there. The page now asks for a setup code. Klonkt shows it in the server
  log as a ready-made link and keeps it in `.setup-code` next to the database,
  until the first account exists. Sites that already have an account notice
  nothing. For unattended installs, set `KLONKT_SETUP_CODE`. The installer and
  `klonkt-add-instance.sh` end with the link; `klonkt-setup-link.sh` shows it
  again.

## [2.0.13] · 2026-12-22

### Fixed
- **A site on an emoji domain works on Node 20 too.** Some emoji contain an
  invisible joiner, and Node 20 refuses such a domain as an address where
  Node 24 accepts it. On that site every form was refused with "Ongeldige
  origin" (signing in, posting, replying), live updates never connected and an
  OpenWebAuth sign-in ended in a 500. Klonkt now reads its own address itself
  when Node cannot. Other servers on Node 20 still cannot reach such a site;
  that takes a newer Node on their side.

## [2.0.12] · 2026-12-22

### Fixed
- **Pages no longer fail on odd data.** A `null` among a site's profile links
  gave a 500 on the home page, `/links` and `/downloads`; a `null` in a remote
  post's media did the same to the whole Cirkel.
- **Bad form input no longer hangs a request.** A newsletter or show signup
  with an e-mail field sent twice (or as a number) left the request hanging
  until it timed out. Every async route that throws now shows the error page.
- **No redirect loop on `?owt[]=`.** A list-shaped sign-in token sent the page
  to itself forever.
- **The author link in the outbox points to the site again**, not to a
  `/user/…` page that no longer exists.
- **Database times are read as UTC.** On a server outside UTC, the RSS feed,
  the `published` date of the actor and its tracks, and what counts as unread
  were off by an hour or two.

### Security
- **No script injection through JSON in pages.** A track title, post title or
  remote display name containing `</script>` could break out of the page's
  data blocks (embed player, structured data, site tracks, guardian state).
- **Fans-only and paid posts stay behind the wall in public collections.** A
  playlist or track collection borrowed the title, text and cover of a
  fans-only post, and the full text of a paid post without an excerpt. Now a
  fans-only post lends nothing, and a paid post only its teaser.

These came out of the Rust port's comparison with Node, where they were fixed
on purpose.

## [2.0.11] · 2026-12-22

### Changed
- **Klonkt-PAP: Last activity includes app use.** In instance management, an
  account's Last activity now also counts the last time the app (Shaer, over
  ActivityPub C2S) used the account, not only moderation actions and reports.
  Signing out of the app does not reset it.

## [2.0.10] · 2026-12-22

### Changed
- **The News feed decides for itself which updates matter.** The check that
  skips updates that can't affect the open view (another account in a filtered
  feed, posts without sound under Audio, likes on posts not on screen) now runs
  in the page instead of the service worker. It works the same, with fewer
  moving parts; two tabs with the same view each fetch their own update.

## [2.0.9] · 2026-12-22

### Changed
- **The dashboard updates per post, not per pane.** A new post slides in at the
  top of the News feed without reloading the feed. If you are scrolled down,
  typing or playing something, a small "N new ↑" pill waits instead and inserts
  them when you tap it or scroll back up. Edited, liked and deleted posts change
  in place; a post you are busy with waits until you are done. The service
  worker decides per change whether it can affect the view you have open (a
  feed filtered on one account skips everyone else's posts, the Audio filter
  skips posts without sound) and fetches the feed once for all open tabs. Messages and Connect keep
  refreshing themselves inside the page, as before.

## [2.0.8] · 2026-12-21

### Added
- **Load more on purpose, without hunting for the button.** At the bottom of a
  feed, pause, then press the space bar three times quickly (within 800 ms)
  to load the next page. Holding or hammering the key does not count, not even
  right after a load. On a touchscreen, pull up past the end until the button lights up, then
  let go. Still no endless scrolling: it only loads when you ask.

### Changed
- **Paid posts: connect your Patreon campaign with one button.** Admin → Paid
  posts now asks only for your Patreon client id and secret, plus a default
  amount. "Connect with Patreon" takes you to Patreon once; the creator token,
  your campaign and its public page come back by themselves, so the campaign id
  and the two tokens no longer have to be copied over. Existing connections keep
  working. Saving a different client id forgets the old token: connect again
  after that.

## [2.0.7] · 2026-12-18

### Fixed
- **Approve and Reject work in the app.** Answering a follow request from Shaer
  always failed: the server only knew adoptions there, so the request stayed
  open. Only the web page worked. The app, the web and a guardian's answer from
  another server now go through the same code, in both directions.
- **A guardian sees who their child wants to follow.** If they live on the same
  server, that request never reached the guardian's app, and the child kept
  waiting. A yes from a guardian on another server was received but not read.
- **A guardian sees where a follow request stands.** When a child and its
  guardians live on the same server, the app said "0 of 0 guardians approved",
  and offered the buttons again to someone who had already answered. It now
  gets the real count, how many are needed, and whether you voted.

## [2.0.6] · 2026-12-18

### Fixed
- **An update reaches the player too.** The audio player and the stylesheets were
  cached for a year under a hand-kept version number, so after 2.0.5 returning
  visitors still ran the old player: the cassette said 41:01 while the counter
  counted per track. Every script, stylesheet and module URL now carries a
  hash of the file's contents: only a file that actually changed gets a new
  URL, so an update no longer makes visitors fetch everything again.

## [2.0.5] · 2026-12-18

### Changed
- **The guardian page is built for more than one person in your care.** A new
  layout shows everyone you look after side by side, and the buoy logo stands
  on its own.

### Fixed
- **A mixtape is a tape again.** Since 9 December the web player treated it as a
  playlist: tracks you could pick, and a seek bar for the current track only.
  Now the seek bar and the counter run over the whole tape again, clicking the
  bar winds to that spot even if it is three tracks on, and the track list on
  the cassette, in the player and in the Hub is something to read, not to pick
  from. Rewind and fast-forward stay the way to move around.

### Security
- **A photo no longer tells where it was taken.** Phones write the place into a
  photo, often to within a few metres, and everything under /media is public.
  Every upload now loses everything next to the picture or the sound before it
  is stored: location, camera, comments. Nothing is re-encoded; a photo keeps
  which way is up and its colours, a film or recording keeps its title, artist
  and cover. A file that cannot be read is refused instead of kept as it came.
  For what was uploaded before, `scripts/strip-media-places.mjs` finds the
  files that carry a place and cleans just those.

## [2.0.4] · 2026-12-17

### Fixed
- **You can report a private message.** Reporting one from Shaer always failed,
  because Klonkt treated a message to one person as unreadable, even for that
  person. Now whoever received it can report it. If the sender is on the same
  server, the moderators get the text of that one message and nothing else from
  the conversation; otherwise the report goes to the sender's server.

## [2.0.3] · 2026-12-17

### Added
- **Klonkt-PAP: members can delete their own account.** Under Account, or from
  Shaer. The account closes right away and is erased after 14 days; until then
  you can download everything, move, change your mind, or have it erased at
  once. Your username stays reserved, so nobody can take over your address. A
  child asks their guardians first, and guardians get a permission for it.
- **Klonkt-PAP: take everything with you.** Two downloads for every member: your
  posts and media, which another Klonkt can import, and your other data,
  including both sides of your conversations as readable text.

### Changed
- **A conversation stays whole when someone leaves.** It belongs to everyone in
  it: you can end it, but not undo it for someone else. If someone deletes their
  account, the private messages they sent you stay with you, with their photos
  if they are on the same server. Servers holding such a conversation are asked
  to delete the rest without the conversation.

### Fixed
- **An account deleted elsewhere is now deleted here too.** Klonkt ignored that
  message, so the posts, replies and likes of someone who had left stayed. A
  child's last guardian stays listed, so the child's limits do not vanish.
- **The activity list for administrators shows names again** instead of internal
  ids.
- **Undoing a boost now works on Mastodon too.** Mastodon only removes a boost
  when the undo names the same id, and Klonkt sent a new one each time. Boosts
  from before this version stay there. If someone you follow undoes a boost, the
  post now also leaves your feed.

## [2.0.2] · 2026-12-16

### Changed
- **An app can edit who a reply mentions.** Shaer now lets you add and remove
  the people a reply mentions. Klonkt honours an empty list (nobody is
  mentioned, not even the author), links each person to their profile page, and
  uses the name they go by instead of the number in their address. In a private
  reply, someone you name in the text becomes a link there and is no longer
  repeated at the start.
- **You can change who a reply mentions after sending it.** Editing a reply now
  shows the people it mentions, in Klonkt and in Shaer, and you can remove or
  add them. Someone you add gets the reply as a new one; everyone who already
  had it gets the edit. A private message keeps its recipients.
- **Your own change shows up in a thread right away,** instead of after up to
  two minutes.

### Fixed
- **Deleting or editing a reply reaches everyone who got it.** With several
  people mentioned, only the first one heard about it: two out of three kept a
  private message you had deleted. Klonkt now remembers where a reply went. The
  deletion of a private message also no longer goes to your followers.
- **A received message follows its sender.** If someone edits or deletes a
  message they sent you, it now changes or disappears in your Messages too. A
  child's call for help stays with the guardian, even when it is deleted.
- **On a shared server, a reply reaches the others there.** On a Klonkt with
  several people, a Friends or Public reply to someone on the same server never
  arrived, and neither did a mention. Under the post it appeared as if the
  author of the post had written it. Both now work as they do between servers.

### Security
- **A friends-only reply that mentions nobody stays friends-only.** If you
  removed everyone from the mentions bar, the reply was addressed to the public
  instead of to your followers.
- **Delivery within one server is signed and checked too.** Between two accounts
  on the same server, Klonkt used to take the sender's word. Now only the
  network is skipped: the receiver verifies the signature as always.
- **Sites on one server are closed off from each other.** With the new systemd
  unit a site only sees its own data, not another site's database or `.env`.
  New installs give the code its own user, `klonkt-deploy`, so a site can read
  its code but not change it, and `klonkt-update` runs git and npm as the owner
  of the code instead of as root. See `deploy/MULTI-INSTANCE.md`.

## [2.0.1] · 2026-12-14

### Added
- **Related posts from your Cirkel.** The three related posts under a post now
  come from your own site and your Cirkel together: posts that share a tag come
  first, whoever wrote them, and posts from around the same date fill the rest,
  taking turns between yours and the Cirkel's, so every post gets its own
  selection. Only what the public Cirkel page may show appears
  there. A Cirkel card names its source and opens the original post; behind a
  content warning it shows the warning, not the text.

### Changed
- **Messages open as a chat.** A conversation in the dashboard opens as a chat;
  the standalone page reads from old to new and stays open after you reply, and
  the buttons in the chat bar have room again.
- **Hub:** the media player's header and a post's title are centred.
- **News:** an edited post gets the card of its new link.
- **A sender's key is remembered.** Klonkt used to fetch the sender's public
  key again for every incoming activity, often as a signed request. It now
  keeps keys for 12 hours (up to 2,000 senders) and fetches again only when a
  signature no longer matches, at most once a minute per sender. A sender that
  updates, deletes or moves its own account is forgotten right away.

### Removed
- **The Ward PWA (`/ward`).** It is gone from main. The ward mode and the
  Guardian PWA stay.

### Fixed
- **The volume control is back** in the player.
- **Thumbnails** no longer start ffmpeg for a folder or an SVG.
- **`klonkt-update`** checks the newly installed packages strictly before it
  restarts Klonkt.
- **"Are you sure?" is asked again before moving a site.** The question was an
  inline script, which the content security policy blocks, so the form was
  sent without asking. It now uses the same confirmation as the other forms.
- **The reply editor's stylesheet carries a version,** so a returning visitor
  gets the new one after an update instead of a copy cached for up to a year.

### Security
- **A new password signs out everywhere else.** Resetting your password, or
  changing it under Account, used to leave every existing session signed in.
  Yet you usually reset because you think someone else got in, and that person
  stayed in. Now a reset signs out every session and every linked app, such as
  Shaer; changing your password signs out all of them except the one you are
  using. The emergency `npm run reset-admin` does the same. Apps ask you to
  sign in again.
- **Our signature only goes where it is asked for.** When another server
  forwards a reply in one of your threads, Klonkt fetches the original to
  check it. A stranger chooses that address, and Klonkt used to retry it
  signed after any failure, so anyone could make it knock on any server with
  your site's name on the request. Now it signs only when the other server
  asks for it (401 or 403), checks that what comes back really is a reply to
  you, and limits how many of these fetches one sending server can cause per
  target server. The same 401/403 rule applies when fetching a sender's key.
  A redirect to another host no longer carries the signature along.
- **A password reset no longer gives away who has an account.** The page
  already said the same thing for every address, but for a known address it
  first waited for the mail server, so the response time told the difference.
  The mail now goes out after the page. The reset form itself now allows ten
  attempts per 15 minutes.
- **Dependency updates.** sanitize-html 2.18.2 (several ways to sneak HTML past
  the filter), proxy-addr 2.0.8 (a spoofable client address behind a proxy),
  nodemailer 10.6.7, express 4.22.3, body-parser 1.20.9 and qs 6.16.3 (denial
  of service), plus smaller fixes deeper in the tree. Nodemailer 10 needs
  Node.js 20 or newer, which Klonkt already required. Still open: uuid, whose
  advisory concerns v3, v5 and v6; Klonkt only uses v4.
- **Two fetches no longer reach inside the server.** A boost from someone you
  follow, and following a site by its bare domain, fetched their URL without
  the check that every other fetch has. Someone you follow could boost an
  internal address (or a public one that redirects inward) and make the
  server fetch it; on a shared Klonkt, any account could probe internal
  addresses by following a domain that points inward. Both now refuse
  internal addresses on every hop.
- **A shared Klonkt signs only on behalf of the user a request concerns.**
  When Klonkt has to sign a fetch nobody asked for (checking a sender's key,
  a forwarded reply, a boost, a re-check), a shared Klonkt used to sign as
  its first site: one real user's name, and with authorized fetch their
  access, under requests they never made. Now it signs as the user it
  concerns: a local follower of the sender, the owner of what is asked for,
  the user an activity names, the follower a boost is for. If there is no
  such user, it does not sign. What comes back signed is only used if that
  user may see it, and then exactly as if it had been delivered to them, so a
  missed direct reply still gets its second chance. A single-owner Klonkt
  keeps signing as its owner when nobody else fits. Boosts of posts behind
  authorized fetch now arrive too.
- **A guard on whose name goes under a signature.** Every web request, app
  token, own inbox and background task now records which user it acts for,
  and a signed fetch as anyone else is reported in the log
  (`[AP] bewaking: …`). For now it only reports; set
  `KLONKT_SIGNER_GUARD=enforce` to refuse such a signature instead (the fetch
  then goes out unsigned), or `off` to disable the check.
- **An archive can no longer unpack into more than the server holds.** Importing
  a site archive unpacked every entry in full, with no limit. A zip of a few
  hundred kilobytes can grow to gigabytes, so one bad archive could take the
  server down. Unpacked, an archive may now be at most 1 GB in total and 512 MB
  per file, with at most 20,000 files. An archive that claims to be smaller than
  it is gets stopped while unpacking. Compression methods other than "stored"
  and deflate are refused instead of being read as raw bytes.
- **Your private collections are no longer marked as publicly cacheable.**
  ActivityPub responses defaulted to "public, may be cached for two minutes",
  including your inbox, messages, likes and blocks when an app such as Shaer
  asked for them with your token. A browser or the app's own cache could keep
  your direct messages as if they were public. A request with a token now gets
  a private answer that is not stored, and every ActivityPub response says that
  it depends on the token.

## [2.0.0] · 2026-12-09

### Added
- **The Ward PWA (`/ward`): Shaer's safety net in the browser.** For wards who
  cannot or will not install the app: who watches over you, whether that safety
  net is intact (misconfigured is orange, unreachable is grey, healthy stays
  quiet), and what is waiting for your guardians. A full-width help button and a
  draggable lifebuoy send a direct message to all guardians, carrying the actual
  post you dropped it on. The feed renders posts exactly like News; the composer
  takes photo, audio and video and goes through the same compose gate as the app,
  so a gated ward cannot route around their guardians in the browser. A
  persistent mini player keeps music going across refreshes, eight Shaer colour
  themes tint the app, and cards sit in a light, gapless masonry layout.
- **The avatar sky behind the cards.** Switch from cards to a living sky of
  everyone you talk with: recent conversations float closer to the centre. Tap a
  face to open the conversation over the sky, drag the waving hand onto a face
  for a quick reply or a wave, and use the (+) in the middle to start a
  conversation with anyone you are connected to. Pan, pinch-to-zoom, mouse-wheel
  and keyboard zoom; double-tap empty sky to bring everyone back into view.
  Redesigned in Shaer style with frosted-glass cards.
- **My Activity.** A new page in the profile menu with everything you boosted,
  liked, replied to, posted, followed and blocked — with tabs, search and
  one-click undo for boosts and likes.
- **Layout themes, chosen by the admin.** A layout is now a package
  (`src/themes/<id>/theme.json` plus its stylesheet) built against a markup
  contract, and the sidebar layout is the first built-in theme; it also works on
  the Hub and Fediverse dashboards. The site admin picks it in the site settings.
  Visitors no longer switch layouts themselves, and `?layout=` is a preview for
  site managers only. Admin pages always keep the standard header, so a broken
  theme can never lock you out of the setting that turns it off. The actor
  advertises the chosen theme as `shaer:theme`.
- **Fediverse media in the unified Media Player.** Audio, mixtapes, video and
  embeds from the News timeline play in the same persistent Media Player as Hub
  and local media, and remote Klonkt audio is shown as a native Hub-style
  tracklist.
- **Hub feed search.** The Hub feed has its own search bar; the top-nav search is
  hidden on the dashboards.
- **Threads, likes and friends-only replies over ActivityPub (for Shaer).**
  Replies collections now go one level at a time, and a reply has its own
  collection. `/ap/users/:slug/chain?object=…` walks a reply chain upwards on the
  server, signed, so every origin decides for itself whether to answer this
  reader. Signed requests on a note's replies get the friends-only replies they
  are allowed to read. The owner gets a `/liked` collection (AP §5.5) of liked
  posts, replies and messages, and conversation reads carry `shaer:liked`, so a
  like on a message survives a reload in the app.

### Changed
- **The cassette seekbar follows the current track.** Instead of one continuous
  timeline for the whole mixtape, the seekbar shows the track that is playing and
  advances to the next on its own, on desktop and mobile. Tracks can be picked
  directly in a mixtape, and the tape packs stay in sync.
- **Boosts is now My Activity, and Connect left the desktop profile menu.** The
  dashboards already take you to Connect.
- **Less wasted space.** Tighter spacing across layouts, horizontal padding in
  the News feed, and cover-only feed images full width on mobile and half width
  on desktop.

### Fixed
- **Avatars in the ward sky and on My Activity.** The sky loaded avatars with a
  CORS request that Klonkt servers do not answer, so only initials showed; it
  now loads them through the site itself. My Activity asked for a thumbnail size
  the server does not make.
- **Boosts surface in the Cirkel feed at the moment you boosted them**, and
  undoing a boost or like made from the News feed works.
- **Hub tracks carry their length to the player**, so a 41-minute tape no longer
  reads 6:10.
- **Mixtapes no longer take over the track context of albums and playlists**,
  and the Hub's recently-played list no longer mixes with multi-track albums.
- **Cassette and Media Player polish.** No more reel glitches when switching
  tracks; mobile full-screen queue selection, iOS seeking and tape packs, and
  wind release work; YouTube mounts reliably; video follows the mobile sheet
  swipe; the queue is no longer clipped vertically; and long text no longer
  overflows.
- **The restart warning in the MOTD only shows when the running code is really
  older**, not after a pull that only touched scripts, docs or tests.
- **The envelope on the new-message button** in the Messages panel is larger.

## [1.8.0] · 2026-12-08

### Added
- **Mixtape as its own post type, played like a real cassette deck.** A mixtape
  is now a first-class post type in the composer and on the wire — one
  continuous cassette instead of a tracklist with jump buttons. The cassette
  features live spinning reels, scaling tape packs, a `cqi`-scaled label
  sticker, and a 4-button 3D mechanical deck (**Rewind**, latched **Play**,
  **Stop** that pauses while preserving position and pops Play back up, and
  **Fast Forward** with hold-to-wind acceleration). In MSE browsers all tracks
  chain into one continuous seekable timeline so you can seek or wind smoothly
  across the entire mixtape.
- **Dedicated Klonkt Hub (`/hub`) and 4-column Fediverse desktop dashboards.**
  Hub and Fediverse now live cleanly on their own full-height resizable
  dashboards: 4 resizable columns on Fediverse (Connect, News, Media Player,
  Messages) and a 3-column Hub workspace (Klonkts channel directory, Hub feed
  with compact title and golden verified artist seals, and unified Media Player
  with *Recently played at the Hub* and *Played by You* play-count lists).
  Mobile uses a 4-tab bar (*Connect | News | Hub | Messages*) and a full-screen
  now-playing sheet with cassette support, 16:9 video, and *Played by You* /
  *Recently at Hub* tabs.
- **One persistent Media Player for everything, with PiP and single-post jump.**
  Local audio, Hub audio, Mixtapes, native video, and embeds (YouTube,
  SoundCloud, Spotify, Vimeo, PeerTube, Apple Music, Tidal, Deezer) all run
  through the single `pcmsAudioPlayer`, docking into the Hub/Fediverse Media
  Player and popping into Picture-in-Picture when navigating away. Clicking the
  track title in the desktop bottom player jumps straight to that single Hub
  post (`/hub?post=...`) with both **Back to all Klonkts** and **Back to this
  user** buttons.
- **Klonkt Hub onboarding, live status tracker, and opt-out settings.** A live
  status modal lets site owners join Klonkt Hub, track verification and syncing
  steps in real time, and disconnect cleanly when desired.
- **Redesigned top navigation with default "Follow via the fediverse" button.**
  Uniform frosted-glass topbar with notifications bell dropdown, language
  switcher, Hub/Fediverse shortcuts, and a default **Follow via the fediverse**
  button in the header that opens the server-entry dialog so anyone can follow
  from their own Fediverse instance.
- **Emoji Stories, unified search, and fediverse moderation polish.** Emoji
  Stories can be edited, duplicated, and include source attribution; search is a
  single unified surface that also resolves `@user@server` handles and remote
  Fediverse posts; blocks and follower removals now send `Block` /
  `Undo(Block)` and `Reject(Follow)` over the wire.
- **PAP management and `reset-user` CLI.** PAP reports and audit rules render
  as cards, and `npm run reset-user` resets a specific member's password for an
  instance.

### Fixed
- **Post-content images and lightbox across Hub and Fediverse dashboards.**
  Additional images embedded in post HTML are fetched and displayed in both Hub
  and Fediverse feeds, and clicking any image in the Hub feed opens the photo
  lightbox.
- **Self-heal v23 restores older mixtapes.** Timeline entries ingested before
  mixtape wrappers existed are automatically repaired even outside the latest
  200 rows.
- **Clean media & dashboard ergonomics.** Topnav dropdown menus now always stay
  above docked and PiP video in the Media Player; duplicate player controls are
  hidden for desktop YouTube embeds; mobile shows a localized notice when
  third-party embeds cannot play in the background; Hub opt-out confirmation
  respects `[hidden]`; and view/scroll state persists when switching between
  Frontpage, Fediverse, and Hub.
- **Reader scrolling without Lenis.** Reading view now uses smooth native
  scrolling without Lenis; client-side JS syntax and importmap cache-busting
  are verified automatically in tests.

## [1.7.2] · 2026-08-21

### Fixed
- **The SEO & social panel could not save anything.** Two lines of the
  MusicBrainz link ended up *inside* the template literal holding the `UPDATE`,
  so they were text in the SQL instead of code, and every save failed with
  `near "/": syntax error`. Four route-level tests now cover the save,
  including that the link reaches the actor document.

## [1.7.1] · 2026-08-21

### Fixed
- **Resetting a forgotten admin password works across multi-instance setups.**
  Pass `npm run reset-admin -- --instance <slug>` to load
  `/var/lib/klonkt/<slug>/.env`; the script never creates an empty database when
  the configured file is missing.

## [1.7.0] · 2026-08-21

### Added
- **Your music travels as music, not as a link to it.** A track used to federate
  as a note with a file hanging off it, so a remote server saw a text with an
  attachment and nothing that said "this is a release by this artist". Tracks are
  now first-class Audio objects, an album is its own object on the wire, and the
  outbox carries the discography. Playlists federate as ActivityPub collections
  and are discoverable as such. The shapes follow what Funkwhale already speaks,
  so a Klonkt release lands in a Funkwhale library instead of being dropped.
- **A post is the release.** Loose tracks in one post are gathered into a
  collection, the release date and the MusicBrainz release id ride along, and the
  hashtags are read from the raw text rather than the rendered version — which is
  why they used to arrive as nonsense, or not at all.
- **Claim yourself in MusicBrainz.** Under Admin → Audio you can look yourself up
  and confirm "this is me". The link goes on the wire as `schema:sameAs`, so
  other servers can tie your Klonkt to the artist you already are elsewhere.
- **The whole site as a music channel.** `/tracks.xml` publishes everything you
  released as one feed, for players that speak RSS rather than ActivityPub.
- **Take your account somewhere else, and take everything with you (FEP-1580).**
  Your posts, your audio, the covers, the playlists and the GUIDs all move, your
  following list travels as a CSV you can upload or paste, and the guardianship
  moves before the follow does — the other order left a ward briefly unwatched.
  A moved account locks on the outgoing side, so nothing new leaves an address
  you no longer use. It is one page now, in steps, instead of scattered options.
- **A reading view, next to Timeline and Grid.** One post fills the screen, the
  neighbours stand ready on either side, and scrolling snaps to the top of the
  next post. Each site chooses for itself: reading, timeline, or timeline on
  desktop with reading on a phone.
- **Guests can sign in with the account they already have (OpenWebAuth).** A fan
  logs in through their own Klonkt and becomes a follower here, not another
  account holder with another password. Two Klonkts can introduce each other, so
  this works in both directions.
- **Eight guardianship gates that actually switch.** The gate panel is a cockpit:
  every gate visible, each chip carrying its own state, and the apps are told
  what is gated before they try. Replying is its own gate, follow requests are
  decided by majority when there are several guardians, a ward can raise a
  question itself, and a logbook keeps the reason a decision was made.
- **Approve followers first, if you want to.** A follow request waits for your
  yes, and until then the requester sees none of your posts.
- **Every collection paginates.** The outbox now serves `first` and `last` and
  really walks its pages. Funkwhale refused it outright without them, so an
  unpaginated collection was not a cosmetic issue but a closed door.
- **Conversations know what you have read.** Unread is counted per conversation,
  a read is an event rather than a guess, and a waiting read answers with the
  difference — no more polling for a whole list to find one new line.
- **Apple Music and YouTube playlists embed properly**, with the same parsing the
  hub uses and a height that matches what you actually embedded.
- **Messages is one conversation view.** Messages, Conversations and Sent were
  three separate filters, so a single exchange fell apart: what you sent sat
  under Sent, what came back under one of the other two, and you had to switch
  filters to follow a thread. They are now one Conversations view in which sent
  and received sit in the same thread, oldest at the top, with your own
  contributions marked. Four filters remain: All, Conversations, Activity and
  Moderation.
- **A conversation says what it is about.** When a thread hangs off one of your
  posts, its header links to that post. Without it a reply in a list is
  impossible to place. Threads that are not about a post run per person instead.
- **Posts in Messages look like posts.** Formatting, images, audio, video, quote
  cards and link previews now render the same way they do in News, including on
  the messages you sent yourself — a photo you attached used to arrive as bare
  text on your own screen while everyone else saw the picture.
- **The Guardian app shows a ward's posts in full.** The same gap sat in the
  guardian view: a post from your ward arrived without its media, quote card or
  emoji, which is exactly the post a guardian needs to be able to judge. A
  content warning still stays collapsed there, as before.
- **Reply from inside a conversation.** A thread has its own reply editor, the
  rich one with formatting, media and a language picker. Waving stays a separate
  button next to it: a wave is a nudge, not an answer.

### Fixed
- **The thread under a remote post is fetched through your own server and never
  stored.** Replies, like and boost status and the FEP-9098 emoji now come along,
  and the next page is read too — before, a long thread stopped halfway.
- **The rate limiter counted the whole site instead of the caller**, so a busy
  site handed out 429s to everyone. Related: whether to trust a proxy belongs to
  where you run, not to whether you are in development or production.
- **A live clock in the response turned the long poll into a loop.** The answer
  changed every second, so it never waited — it just kept coming back.
- **The editor survives a page change.** Modules wired to elements restart on
  every navigation, so the edit page loads its editor again after a back button,
  and saving without a module no longer wiped what you wrote.
- **A slug is a local key, not a name on the wire.** Half names, missing names
  and three spellings of the same name all came from treating one as the other.
- **The circle fell over on a media field that was not a list**, which took the
  whole page with it rather than the one post.
- **People on privacy-strict servers can follow you again.** Some servers only
  hand out an account's public key to a signed request. Klonkt asked without
  signing, got turned away, and could therefore not check the follow request that
  had just arrived — so it was refused, and the other server kept retrying for
  days. Klonkt now signs that lookup, and those follows go through. This also
  affected everything else fetched from such a server: profiles, posts and
  replies.
- **Replies from other people now arrive in threads.** When someone replied to a
  post in a conversation you were part of, their server forwarded that reply to
  you — and it was turned away, because the forwarding server signs with its own
  key rather than the author's. Threads were quietly incomplete on your side.
  Such a reply is now checked at the source instead of being refused: the post is
  fetched from the server that hosts it, and only what comes back from there is
  stored. A forwarded delete is still refused, because a deleted post cannot be
  checked.
- **A like or boost looks the same everywhere.** The same post could show as
  liked in News and as not liked on the interact page, because both kept their
  own record. There is one record now, so the buttons agree — including for
  everything you reacted to before this release, which is carried over
  automatically when the site updates.
- **A like from an app now sticks.** Liking a post from Shaer was stored, but
  the app never got that back, so the heart popped off again on the next reload
  — and because the app never saw the like, it could only offer "like" again and
  never undo it. Un-liking from an app now works.

### Security
- **Paid posts leaked their full content through the outbox and the follower
  backfill.** The redaction itself worked; the queries handed it a row without
  the `paid` column, so the gate read `undefined`, waved everything through and
  said nothing. Both queries now select what they decide on, and a test guards
  the class of mistake rather than this one instance of it.
- **Fan-only posts went out with a public label.** They were addressed correctly
  but described as public, which is exactly the sort of contradiction a remote
  server resolves in the wrong direction.
- **A cross-tenant leak in the tracker export.** One site could reach another
  site's rows through the exporter.
- **The playlist gate now opens only files that belong to the site itself.**
- **A key is bound to the actor it speaks for.** A signature is only accepted
  when the key, its owner and the actor agree; before, a key could vouch for
  someone it had no relationship with.
- **OpenWebAuth unpacks PKCS#1 v1.5 itself**, without an early exit and with a
  cap on attempts. Node removed the padding mode that used to do this because it
  leaks timing (CVE-2023-46809, the Marvin attack); doing it by hand keeps the
  path constant-time and closes the oracle rather than reopening it.

- **Updated components close seven security advisories.** The heaviest one sat
  in the library that cleans up posts arriving from elsewhere: a carefully built
  post could slip a script past it, and a script running on your page can act as
  if it were you. At the same time mail handling moved three major versions on,
  closing a cluster of holes around sending — among them one where a prepared
  name could smuggle commands into the conversation with the mail server, and
  one where a message could end up at a different domain than the one addressed.
  None of this changes how Klonkt looks or behaves. One advisory is knowingly
  left open: it concerns a way of generating identifiers that Klonkt does not
  use.

## [1.6.0] · 2026-07-31

### Added
- **Guardians (FEP-633c).** An account can now be watched over by one or more
  guardians, the way a child has parents. A guardian offers to look after
  someone; the ward accepts in their own Messages, and any existing guardians
  co-approve, so no one can attach themselves to a child on their own. Once
  agreed, the guardian appears on the ward's actor (`shaer:guardians`) and can
  be reached when the ward calls for help. It builds on ordinary ActivityPub, so
  guardian and ward can live on different servers.
- **A Guardian app you can install.** A separate, installable corner at
  `/guardian` for guardians: add and manage your wards, a message centre for
  incoming calls for help, and its own notifications for help requests and
  guardianship traffic, even with the app closed.
- **Guardianship offers land in your Messages.** When someone offers to become
  your guardian, it shows up in your own Messages as a clear item with Accept
  and Decline, so you answer where you already read your messages instead of
  somewhere separate.
- **The owner can read their inbox over C2S.** A GET on the inbox with the
  account's own bearer returns recent inbound posts (the accounts you follow)
  as Create(Note) items, so a connected app (Shaer) can build a unified feed.
  For everyone else the inbox stays write-only.
- **"Load more" on the feeds.** Solo (home), Cirkel, News and Messages now page
  in blocks of 72 with a "Load more" button instead of a hard cap, so older
  items are reachable. 72 divides by 2, 3 and 4, so the grid views always end on
  a full row. Appending is instant (htmx), the Messages search and filters keep
  working across pages, and the button disappears on the last page.
- **"Interact via the fediverse" next to Share.** On a post, visitors get a
  button beside Share to reply, like or boost from their own fediverse server
  (it asks for your server, then hands off to your instance). Hidden for the
  site owner and when federation is off.
- **FEDERATION.md (FEP-67ff).** The repository root now documents what Klonkt
  speaks on the wire: ActivityPub S2S and C2S, WebFinger, HTTP Signatures,
  NodeInfo 2.1, OAuth (PKCE), the activities and object types it sends and
  receives, the Mastodon-compatible extension terms, and the FEPs it supports or
  tracks. Helps other implementations interoperate.
- **Messages: your poll finished.** When one of your own polls closes, Messages
  shows a "poll finished" item with the final result: a bar per option with its
  percentage, and the number of voters. It lives under the Activity chip and is
  searchable like the rest.
- **Messages: sharper filters and a search box.** The filter chips are now
  Messages (@mentions and private/DM replies), Conversations (public replies),
  Activity (likes, boosts, follows), Moderation (reports) and Sent, next to All.
  A search box filters the list by sender and message text, and combines with
  the active chip. All client-side, instant.
- **The reply editor got a visual clean-up.** Its toolbar now uses the same
  icon set and 32px buttons as the post editor, with active formatting shown
  filled in the accent colour, a framed editor box with a focus ring, and
  tidier language, mention and attachment chips. One editor family across the
  site.
- **The reply editor shows who you are addressing (rich replies, phase 3).** A
  "To:" bar above the editor lists the conversation partners (the author you
  reply to plus the thread's earlier authors) as removable chips, instead of
  cluttering your text with @mentions. Remove a chip and that person is no
  longer mentioned, tagged or pinged; mentions you type yourself stay in the
  text. Editing a sent reply keeps every co-mention intact.
- **Editing a sent reply uses the rich editor too.** The edit forms on Messages
  and the interact page open the same editor as new replies (formatting kept,
  language adjustable, full-screen on phones). Attachments on the reply survive
  an edit untouched.
- **Media in replies (rich replies, phase 2).** Drop, paste or pick images,
  audio and video straight into the reply editor (the paperclip works on
  phones). Files upload to your own site, show as removable chips while you
  write, travel as real attachments on the federated note, and render in your
  thread. A media-only reply (no text) works too.
- **Rich replies (phase 1).** Replying to fediverse comments (inline in the
  thread and on the interact page) now uses a shared rich editor: bold, italic,
  links, lists and quotes, plus a language picker for your reply (sent along as
  the note's language map). On phones the editor opens as a full-screen compose
  view, the pattern that actually works on mobile. Without JavaScript the plain
  text box keeps working. Media in replies is the next phase.
- **Revoke connected apps from your account page.** A "Connected apps" section
  lists every app you authorized over OAuth (name, site, scope, last used) with
  a Revoke button. Tokens you already granted show up too, since they were
  always stored (hashed); the bearer itself is never kept, so revocation is keyed
  on the token hash.
- **The account owner can read their own followers and following over C2S.** The
  `followers` and `following` collections stay count-only for the public
  (privacy), but a request carrying a C2S bearer scoped to that site now returns
  the real actor URIs, so an app (Shaer) can build a friends list. Anonymous
  callers are unchanged.
- **App access via OAuth 2.0 (ActivityPub Client-to-Server, phase 1).** Klonkt
  now speaks the standard AP C2S auth handshake so native and web clients (the
  Shaer apps first) can connect: dynamic client registration (RFC 7591), a
  PKCE authorization-code flow with a consent screen that picks which of your
  sites the app may post as, and bearer tokens (stored hashed, single-use
  codes). The actor document advertises the OAuth and uploadMedia endpoints and
  `/.well-known/oauth-authorization-server` (RFC 8414) exposes the metadata, so
  clients discover everything instead of hardcoding paths. Public clients + PKCE
  only, no client secrets.
- **The outbox accepts posts from apps (C2S, phase 1 complete).** A
  bearer-authenticated `POST` to `/ap/users/:slug/outbox` now drives your account
  from a client: publish a note, reply, like, boost, follow, and undo any of
  those. Activities are translated onto the same delivery machinery the web UI
  uses; a bare Note is wrapped in a Create per the spec; content is sanitized;
  the token is scoped to one site so it can't post as another. Note: this is
  ActivityPub C2S, which the Shaer apps speak. Mastodon clients (Ivory etc.) use
  Mastodon's own API and are not supported by this.

### Fixed
- **OAuth consent now hands off reliably to native apps.** After Allow/Deny, a
  redirect to a native custom scheme (e.g. `com.klonkt.shaer:/oauth`) was a plain
  302, which mobile browsers silently drop. The consent step now serves a tiny
  interstitial for non-http redirect URIs that auto-forwards and offers an "Open
  the app" tap link (a tap reliably launches the app on Android; iOS's web-auth
  session intercepts either way). Web (http/https) clients still get a 302.
- **Visitors can reply to the site owner's own comments.** The "reply via the
  fediverse" button only appeared on comments from others; the site's own
  comments in a thread offered visitors nothing, so you could not respond to
  the author from your own instance.

## [1.5.0] · 2026-07-18

### Added
- **Messages: your replies and notifications on one page.** A single Messages
  tab replaces Replies and Notifications. One stream with filter chips (All,
  Conversations, Activity, Sent): your own sent replies join the conversation
  (with edit and delete), likes and boosts on the same post group into one line,
  private replies carry a lock badge, and items new since your last visit get a
  dot. The interact bookmarklet moved along. Old /fediverse and /notifications
  links redirect to /messages.
- **Connect: your following and followers on one page.** A single Connect tab
  replaces the separate Following and Followers pages, showing each connection's
  direction (following →, follower ←, mutual ↔) and, for accounts you deliver to,
  when they were last reached. Accounts you can no longer reach move to a
  collapsed "Unreachable" section for cleanup. Old /following and /followers
  links redirect to /connect.
- **Moderate incoming replies on your own posts.** As the site owner you can now
  remove a reply from your thread (it stays removed: re-delivery and
  thread-filling are blocked by a tombstone) and report it to its author's
  server, straight from the thread. This also works for private replies, which
  cannot be handled via the fediverse interact flow.

### Fixed
- **A boosted video post keeps its video in the Circle.** Boosting a video-only
  post (Loops.video) stored it without its media, so the Circle showed a bare
  text tile instead of a video thumbnail; re-boosting could even wipe the video
  from an already-cached copy. Boosts now carry the full typed media, and a
  refresh never erases cached media.
- **The interact page title follows your language.** "Interacteer via de
  fediverse" was hardcoded Dutch in the browser tab, even on an English site.
- **The Apple Music icon looks like the Apple logo again.** The old icon was a
  garbled shape.
- **Statistics columns no longer jump around in the 30 and 90 day views.**
  Columns without a date label collapsed slightly; every column now keeps its
  label line.
- **Private replies no longer show on the public post page.** A followers-only
  or direct (DM) reply to your post was rendered in the public thread for
  everyone. Incoming replies now record their fediverse addressing; the public
  thread only shows public and unlisted replies. Private ones still reach you in
  notifications, with the post they belong to.
- **Bare video/audio embeds no longer overflow their column.** A `.webm` /
  `.mp4` / `.mp3` player now fits the content width like the iframe embeds do;
  the width rule previously covered only `iframe`.

## [1.4.0] · 2026-07-14

### Added
- **Followers list with delivery health.** A new Fediverse tab shows who follows
  you and when each account was last reached, so dead accounts stand out and you
  can remove them after a check.
- **Bare media links play inline.** A plain `.webm`, `.mp4` or `.mp3` link now
  renders a native player instead of a dead link.
- **Hashtags, links and mentions are clickable on your site too.** `#tags`, URLs
  and `@mentions` in a post become links on the site itself, not only on the
  federated copy. Mentions are resolved once when you save, so pages stay fast.

### Fixed
- **Replies, comment deletes and reply edits always arrive.** They used to be
  dropped when a server was briefly unreachable; they now go through the retry
  queue like posts do.
- **Video thumbnails for more videos.** Covers from videos with their metadata at
  the end of the file (Loops.video, phone exports) now get a thumbnail instead of
  none.
- **A video-only cover shows a poster on the post page.** It no longer renders
  blank in the Solo view.
- **The installed app no longer shows old data on a shaky start.** A cold launch
  on a poor connection refreshes instead of showing a stale page.
- **The Updates page follows your branch.** On the stable branch you no longer
  see main's changes flagged as "latest".

## [1.3.5] — 2026-07-04

### Fixed
- **Polls keep their cover art when boosted.** A poll with music or an embed was
  federating without its cover, so a boosted poll showed a blank tile; the cover
  now travels with it.
- **The Android app's Updates page shows what's actually installable.** It read
  the newest release branch, which could be ahead of the phone build for a short
  while — pressing update then reinstalled the same version. It now reads the
  version of the phone bundle itself.

## [1.3.4] — 2026-07-04

### Fixed
- **Boosts that lost their cover get it back automatically.** Posts you boosted
  before the cover fix were cached without their artwork; they are refreshed
  once on the next restart. If a post's home server is briefly unreachable at
  that moment, it is retried on the next restarts instead of being skipped for
  good. Boosting a post again now also refreshes its cached copy (cover,
  content) — from the feed as well as the interact page.

## [1.3.3] — 2026-07-03

### Fixed
- **Boosted music posts keep their cover.** When you boosted a track from
  someone you don't follow, the cover art went missing; it now shows, just like
  for people you do follow.

## [1.3.2] — 2026-07-02

### Fixed
- **The Updates page now works in the Android app.** It now shows the newest
  available version, and the update button downloads and installs it right on
  your phone (your posts and settings are kept).

## [1.3.1] — 2026-07-02

### Fixed
- **Music keeps playing in the background on Android.** When a track ended while
  your phone was locked or the app was in the background, the next track would
  start and stop again after a second. The player now feeds the whole queue as
  one continuous stream, so auto-advancing to the next track no longer counts
  as "new" playback that the browser is allowed to pause.

## [1.3.0] — 2026-07-02

### Added
- **Choose a light or dark share card.** The auto-generated share image follows your site theme;
  under Admin → SEO you can now force it light or dark.
- **A mention is now a notification.** When someone on the fediverse mentions you in a post —
  even one that isn't a reply to you — it shows up in your fediverse notifications with a link
  to the original.
- **Cover art on openly shared audio.** A track shared openly on the fediverse now carries its
  cover art (or the post cover), so audio players that support artwork show it instead of a blank tile.
- **Report a post to the fediverse.** From a fediverse post you can now report it to the moderators
  of its own home server, with an optional reason — and if someone reports your site, the report
  shows up in your fediverse notifications.
- **Set a post's language.** Choose the language you wrote a post in — on the fediverse it enables
  timeline language filtering and the translate button.
- **Alt text for images.** Give your cover image a description (and inline images keep their own
  alt text) — it federates to the fediverse and lets screen readers describe the picture.
- **Mention people in a post.** Typing `@user@server` in a post now links to their profile and
  notifies them on the fediverse — even if they don't follow you — just like a mention in a reply.
- **Short videos in the feed autoplay and loop.** An animated cover or a short (≤30s) clip in the
  News feed now plays automatically and loops muted, like a GIF; longer videos keep their controls.
- **Vote on fediverse polls.** A poll from an account you follow now shows in the News feed with its
  options and current results, and you can cast your vote — it federates back like any Mastodon vote.
- **Create your own polls.** A post can now carry a poll (single or multiple choice, with a set
  duration). It federates as a real fediverse poll, so your Mastodon followers can vote from their own
  app; the live results show on the post and the poll closes itself when the time is up.

### Changed
- **Sharing audio openly is now one-way.** Once a track is shared openly on the fediverse the file
  has spread, so "closing" it again would be false security — the editor now locks the choice after
  opening and warns you before you tick it.

### Fixed
- **Remote videos show a preview frame.** A video in the News feed or a Circle tile (e.g. from
  Loops or PeerTube) used to appear as a black box until you pressed play; it now shows a real
  poster frame. (Longer videos keep their player controls by design — only clips under 30 seconds
  autoplay like a GIF.)
- **Mentions, hashtags and links inside brackets now work.** A mention like `(@user@server)`, a
  `(#hashtag)` or a bracketed URL federated as plain text — and the mentioned person was never
  notified. They now link (and notify) like their unbracketed forms.
- **Plain web addresses become links on the fediverse.** A bare URL typed in a post or reply now
  federates as a clickable link instead of plain text.

## [1.2.0] — 2026-07-01

### Added
- **PeerTube videos in the feed.** A PeerTube link in a post now shows an inline player in the News
  feed, like YouTube, Spotify and SoundCloud already did.
- **Light share images.** Sites whose default theme is Light now get a matching light Open Graph card
  when a page is shared, instead of always a dark one.
- **Leave your own visits out of the stats.** As the admin you can now exclude your own IP address
  from your site statistics, for a truer picture of real visitors.
- **Right-click "Save" is turned off on covers, images and videos** — a light bit of friction so the
  artwork isn't one click from being saved (it's friction, not protection).

### Fixed
- **Animated video covers now render correctly everywhere.** In the Circle and the grid they could
  show up as a broken image or a blank tile; they now display as a proper looping video that fills the
  square, centred. Right-clicking a cover gives the normal link menu instead of the browser's video controls.
- **Following someone no longer gets stuck.** A follow whose first delivery fails (the other server
  briefly unreachable) is now retried automatically with backoff, instead of staying on "pending" forever.
- **Boosted posts show their real text** in the Circle, instead of a "RE: <link>" prefix.
- **Hardened fediverse handling** — stricter signature checks on incoming activity, blocks now also
  cover a boost of a blocked author, and pinned-post syncing no longer races when you save several times quickly.

## [1.1.0] — 2026-06-30

### Added
- **Animated covers play smoothly everywhere.** Upload an animated WebP as a cover and Klonkt also
  makes a muted, looping video of it. iOS Safari — where animated WebP is janky — gets the smooth
  video, every other browser keeps the crisp WebP, and on the fediverse the cover federates as a
  video that plays in Mastodon and its apps. Shown on the post, the grid, the feed and related posts.
- **Media library (Admin → Media).** See every uploaded image, where each one is used, copy its URL,
  and clean up unused files in one click — including the leftover video/poster of an animated cover.
  Images, Audio and Playlists now share one tab bar.
- **Share button** at the bottom of every post (native share sheet, or copy link).
- **Replace a track's audio file** without re-creating the track.
- **Music on the fediverse (first step).** Audio posts now carry schema.org *MusicRecording* /
  *MusicAlbum* data, and a per-post toggle can share a hosted track as a real fediverse audio
  attachment that plays in followers' feeds.

### Changed
- **Cleaner embeds on Mastodon.** A post with a YouTube/Spotify/SoundCloud link now lets Mastodon
  show its player card; link-only tracks share their streaming links. The cover still shows in other
  Klonkt feeds. (On your own site nothing changes — the player and cover render as before.)
- **Circles stay in sync the fediverse way** — edits and missed posts catch up automatically via
  standard ActivityPub, so a Circle no longer drifts out of date.
- **Everything Klonkt federates is now valid AS2 / JSON-LD**, guarded by a test, so stricter servers
  accept it.
- The track list is sorted **newest-first**.

### Fixed
- **Animated WebP covers are no longer frozen to a single frame** (the crop editor and the thumbnailer
  left them static).
- **Link-only tracks** (Spotify/YouTube, no uploaded file) can be inserted into a post again.
- **Link previews** (og:image / Twitter card) now use absolute image URLs, so they show on Signal,
  WhatsApp and other scrapers.
- Several **fediverse delivery fixes**: covers/links no longer turn into a black tile on Mastodon,
  raw audio files don't clutter a post that already has a player, and dead links from a renamed
  remote post heal themselves.
- The **mobile feed** loads full-resolution covers; long titles wrap instead of overflowing.
- **Self-hosting updates** are more reliable: re-running the installer keeps your channel, and the
  updater no longer restarts or claims an update when you're already up to date.

## [1.0.0] — 2026-06-30

### Added
- **Klonkt is now on the fediverse (ActivityPub).** Your site is a real fediverse
  account: people on Mastodon — or another Klonkt — can follow you, and your posts
  reach their feeds. You can follow accounts and read their posts in a **News** feed,
  get **notifications**, and **like, boost and reply** to posts. Incoming activity is
  verified, so fake replies, likes and followers are rejected.
- **Anyone can reply, like or boost your posts from the fediverse** — visitors interact
  from their own account (they just enter their server); no account on your site needed.
- **Circles**: follow other Klonkt sites and show each other's public posts in your
  Circle — decentralised, with no central platform.
- **Sensitive (NSFW) posts** with your own content-warning text: blurred with
  click-to-reveal across the site, and shown as a content warning on the fediverse.
- **Block** an account or an entire domain you'd rather not hear from.
- Search now also finds **tracks** (by title, artist and album), playable straight from
  the results with a link to the post they appear in — and post search matches as you type.
- **Live theme preview** in Admin → site settings: accent, theme and palette update
  instantly, before you save.
- Uploaded images are automatically optimised to **WebP** for faster pages.
- A roomier **mobile writing experience**: tap to open a distraction-free fullscreen
  editor, with the formatting toolbar staying in view above the keyboard.
- **Long posts collapse in the News feed** with a *read more* toggle, so a long post no
  longer fills the whole screen — tap to expand or collapse it.
- **See everyone in a Circle**: when a Circle has more than five sites, the member count
  opens a popup that lists them all, so a big Circle no longer hides its members.

### Changed
- **Palettes revised to 8**: the neutral **Klonkt** (gold accent) is the new default,
  plus seven full-colour themes — Forest, Ocean, Teal, Lilac, Sunset, Candy and Amber.
- **Your profile federates more completely**: the links on your profile, the date you
  joined and the accounts you follow now travel along to other servers, so your profile
  looks complete when someone views it from Mastodon or elsewhere.
- **Cover images and avatars are sharper** — resized on the server instead of being
  squeezed by the browser.

### Removed
- **Hub mode** — Klonkt is now **solo or Circles**; you build a collective or label
  through **Circles** (federated, standalone sites).
- **Native comments and Google login** — replies, likes and boosts now run entirely
  through the fediverse.
- **Local favourites (♥)** — replaced by the ⭐ fediverse like.

### Fixed
- **Hashtags and mentions now work in every language and script** (e.g. Japanese, Cyrillic,
  Arabic), both on your site and when federating — not just the Latin alphabet.
- **Switching a site to solo (federation off) works again.** Turning the fediverse off could
  make the whole site return “page not found” instead of just disabling federation; it now
  cleanly switches federation off while the rest of the site keeps working. (Self-hosters:
  update to pick up the fix.)
- The Fediverse and Notifications items now disappear from the menu when federation is off,
  instead of lingering.
- The mini-player jumps and scrolls to the track that's playing — also from an album or
  playlist — and keeps it highlighted.
- Empty album/playlist covers now fall back to the first track's cover.
- A profile photo that broke in the header after the WebP switch now repairs itself.
- Many **mobile post-editor** fixes: reliable scrolling, a formatting toolbar that stays
  put, no page jumps when you tap a button, and a Save bar that sits just above the keyboard.
- **Boosts now reach the original poster** — their server registers the boost and notifies
  them, just like a boost from Mastodon — and a boost is retried if a server is briefly
  unreachable instead of being sent once and forgotten.
- **Unfollowing an account now takes effect on the other server** (it could previously fail
  to register, leaving you still following on their side).

## [1.0.0-beta.2] — 2026-06-19

First release where we actively track the version (shown in the footer — click it for
this page).

### Added
- Release tracking: the version number in the footer links to this changelog page.
- Eight premium features (Patreon-gated): newsletter/mailing list, download-for-email,
  release scheduling + fan-only previews, EPK/press kit, pro statistics, link-in-bio +
  click stats, embeddable player, and show agenda + notify-me.
- Newsletter signup field in the footer (on/off in Admin → Settings).
- SMTP settings configurable in Admin → Settings (no more config-file edit needed), with
  a test-mail button.

### Changed
- Tidier settings forms (stacked labels, full-width inputs).
- EPK/press kit shows the top 10 most-listened tracks.
- Nicer 404 page (mobile-friendly) and clearer login error messages.

### Fixed
- The site-wide audio player wasn't loading any tracks.
- Button text became unreadable on hover.
- Date pickers now follow the theme.
- Back/forward navigation no longer shows a doubled header.
