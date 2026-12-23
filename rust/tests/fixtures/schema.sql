-- Gegenereerd door rust/tools/dump-schema.mjs uit src/config/database.js.
-- Niet met de hand bewerken: draai het script opnieuw na een Node-migratie.

CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT UNIQUE NOT NULL,
    email TEXT UNIQUE NOT NULL,
    password_hash TEXT NOT NULL,
    role TEXT DEFAULT 'member', -- member, admin, god
    avatar_url TEXT,
    bio TEXT,
    theme TEXT DEFAULT 'dark', -- dark, light
    palette TEXT DEFAULT 'sage', -- sage, paper, ocean, forest, stone, midnight, sunset, cream
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
, pap_status TEXT NOT NULL DEFAULT 'approved', pap_moderator INTEGER NOT NULL DEFAULT 0, pap_suspended_at TEXT, pap_closing_at TEXT, pap_delete_at TEXT, reset_token TEXT, reset_token_expires DATETIME, google_sub TEXT, readonly INTEGER DEFAULT 0, lang TEXT);

CREATE TABLE sites (
    id TEXT PRIMARY KEY,
    slug TEXT UNIQUE NOT NULL,
    title TEXT NOT NULL,
    description TEXT,
    tagline TEXT,
    owner_id TEXT NOT NULL,
    parent_site_id TEXT,
    
    -- v9 config fields
    language TEXT DEFAULT 'nl',
    author TEXT,
    palette TEXT DEFAULT 'sage',
    accent TEXT DEFAULT '#c2410c',
    theme_override TEXT,
    
    -- Social/SEO
    social_title TEXT,
    social_description TEXT,
    social_image TEXT,
    og_image_default TEXT,
    default_cover TEXT,
    default_description TEXT,
    canonical TEXT,
    
    -- Verification metas
    google_verification TEXT,
    bing_verification TEXT,
    pinterest_verification TEXT,
    yandex_verification TEXT,
    og_locale TEXT,
    facebook_app_id TEXT,
    
    -- Customization
    custom_css TEXT,
    custom_head_html TEXT,
    custom_foot_html TEXT,
    title_template TEXT DEFAULT '{title} — {site}',
    
    -- Settings
    is_public INTEGER DEFAULT 1,
    closed_circle_mode INTEGER DEFAULT 0,
    robots_index INTEGER DEFAULT 1,
    require_login_to_comment INTEGER DEFAULT 1,
    enable_audio_player INTEGER DEFAULT 1,
    profile_photo TEXT,

    origin_server TEXT DEFAULT 'local',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP, approve_followers INTEGER DEFAULT 1, hub_invite_until INTEGER, mb_artist_id TEXT, mb_artist_name TEXT, allow_circle INTEGER DEFAULT 1, is_primary INTEGER DEFAULT 0, twitter TEXT, schema_type TEXT DEFAULT 'Person', publisher_name TEXT, publisher_url TEXT, publisher_logo TEXT, profile_enabled INTEGER DEFAULT 1, profile_name TEXT, profile_bio TEXT, profile_links TEXT, feed_view_default TEXT DEFAULT 'grid', feed_view_switch INTEGER DEFAULT 1, feed_alt_view TEXT DEFAULT 'reader', reader_full_page INTEGER DEFAULT 0, identity_proofs TEXT, layout TEXT, show_search INTEGER DEFAULT 1, show_archive_link INTEGER DEFAULT 1, external_embeds INTEGER, external_threads INTEGER, gate_replies INTEGER, gate_images INTEGER, gate_messages INTEGER, gate_compose INTEGER, gate_music INTEGER, gate_video INTEGER, gate_quote_cards INTEGER, gate_custom_emoji INTEGER, gate_account_move INTEGER, gate_account_delete INTEGER, gate_following INTEGER, external_playback INTEGER, og_theme TEXT, ap_aliases TEXT, moved_to TEXT, migration_complete INTEGER DEFAULT 1, follow_doors INTEGER DEFAULT 0,
    FOREIGN KEY (owner_id) REFERENCES users(id),
    FOREIGN KEY (parent_site_id) REFERENCES sites(id)
);

CREATE TABLE site_members (
    site_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    role TEXT DEFAULT 'member',
    PRIMARY KEY (site_id, user_id),
    FOREIGN KEY (site_id) REFERENCES sites(id),
    FOREIGN KEY (user_id) REFERENCES users(id)
);

CREATE TABLE posts (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    author_id TEXT NOT NULL,
    title TEXT,
    content TEXT,
    excerpt TEXT,
    status TEXT DEFAULT 'draft',
    cover_image_url TEXT,
    pinned INTEGER DEFAULT 0,
    type TEXT DEFAULT 'post',
    tags TEXT,
    published_at DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    yjs_binary BLOB,
    origin_server TEXT DEFAULT 'local', noindex INTEGER DEFAULT 0, publish_at DATETIME, fan_only INTEGER DEFAULT 0, nsfw INTEGER DEFAULT 0, cover_video_url TEXT, cover_alt TEXT, language TEXT, content_warning TEXT, poll_json TEXT, view_count INTEGER DEFAULT 0, quote_uri TEXT, quote_json TEXT, embed_json TEXT, quote_actor TEXT, content_rendered TEXT, ap_visibility TEXT, paid INTEGER DEFAULT 0, paid_min_cents INTEGER, emoji_story_json TEXT, c2s_attachments TEXT,
    FOREIGN KEY (site_id) REFERENCES sites(id),
    FOREIGN KEY (author_id) REFERENCES users(id),
    UNIQUE (site_id, slug)
);

CREATE TABLE comments (
    id TEXT PRIMARY KEY,
    post_id TEXT NOT NULL,
    author_id TEXT NOT NULL,
    parent_comment_id TEXT,
    content TEXT NOT NULL,
    status TEXT DEFAULT 'pending',
    yjs_binary BLOB,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (post_id) REFERENCES posts(id),
    FOREIGN KEY (author_id) REFERENCES users(id),
    FOREIGN KEY (parent_comment_id) REFERENCES comments(id)
);

CREATE TABLE conversations (
    id TEXT PRIMARY KEY,
    user_a_id TEXT NOT NULL,
    user_b_id TEXT NOT NULL,
    site_id TEXT,
    last_message_at DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (user_a_id) REFERENCES users(id),
    FOREIGN KEY (user_b_id) REFERENCES users(id),
    FOREIGN KEY (site_id) REFERENCES sites(id),
    UNIQUE (user_a_id, user_b_id, site_id)
);

CREATE TABLE messages (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL,
    author_id TEXT NOT NULL,
    content TEXT NOT NULL,
    read_at DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (conversation_id) REFERENCES conversations(id),
    FOREIGN KEY (author_id) REFERENCES users(id)
);

CREATE TABLE media (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    filename TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    size INTEGER NOT NULL,
    storage_path TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (site_id) REFERENCES sites(id)
);

CREATE TABLE audio_tracks (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    duration INTEGER,
    media_id TEXT,
    position INTEGER DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP, cover_url TEXT, album TEXT, play_count INTEGER DEFAULT 0, downloadable INTEGER DEFAULT 0, credit TEXT, license TEXT, link_spotify TEXT, link_youtube TEXT, link_soundcloud TEXT, fedi_open INTEGER DEFAULT 0,
    FOREIGN KEY (site_id) REFERENCES sites(id),
    FOREIGN KEY (media_id) REFERENCES media(id)
);

CREATE TABLE playlists (
    id TEXT PRIMARY KEY,                    -- slug-style id, e.g. "ai-covers"
    site_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT,
    year INTEGER,
    cover_url TEXT,
    kind TEXT DEFAULT 'album',              -- 'album' | 'playlist'
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP, release_date TEXT, mb_release_id TEXT,
    FOREIGN KEY (site_id) REFERENCES sites(id)
);

CREATE TABLE playlist_tracks (
    playlist_id TEXT NOT NULL,
    track_id TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (playlist_id, track_id),
    FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
    FOREIGN KEY (track_id) REFERENCES audio_tracks(id) ON DELETE CASCADE
);

CREATE INDEX idx_playlist_tracks_pos
    ON playlist_tracks(playlist_id, position);

CREATE TABLE notifications (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    type TEXT,
    title TEXT,
    message TEXT,
    link TEXT,
    read_at DATETIME,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (user_id) REFERENCES users(id)
);

CREATE VIRTUAL TABLE posts_fts USING fts5(
    content,
    title,
    author,
    post_id UNINDEXED
);

CREATE TABLE federation_log (
    id TEXT PRIMARY KEY,
    entity_type TEXT,
    entity_id TEXT,
    origin_server TEXT,
    action TEXT,
    yjs_update BLOB,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE sessions (
    sid TEXT PRIMARY KEY,
    data TEXT,
    expiresAt DATETIME
);

CREATE INDEX idx_posts_site ON posts(site_id);

CREATE INDEX idx_posts_status ON posts(status);

CREATE INDEX idx_comments_post ON comments(post_id);

CREATE INDEX idx_messages_conv ON messages(conversation_id);

CREATE INDEX idx_notifications_user ON notifications(user_id);

CREATE TABLE account_app_use (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    used_at TEXT NOT NULL
  );

CREATE TABLE videos (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    upload_size INTEGER NOT NULL,
    size INTEGER,
    duration REAL,
    width INTEGER,
    height INTEGER,
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
  );

CREATE TABLE pap_departed (
    slug TEXT PRIMARY KEY,
    deleted_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    files TEXT,
    held INTEGER NOT NULL DEFAULT 0
  );

CREATE TABLE pap_media_owners (
    path TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE
  );

CREATE TABLE ap_pending_follows (
    id TEXT PRIMARY KEY,
    ward_slug TEXT NOT NULL,
    follower_uri TEXT NOT NULL,
    follower_inbox TEXT,
    follower_shared_inbox TEXT,
    follower_name TEXT,
    follower_handle TEXT,
    follower_icon TEXT,
    activity_json TEXT,
    quorum TEXT DEFAULT 'any',
    status TEXT DEFAULT 'pending',
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
  );

CREATE TABLE ap_pending_follow_approvals (
    follow_id TEXT NOT NULL,
    guardian_uri TEXT NOT NULL,
    decision TEXT NOT NULL,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (follow_id, guardian_uri)
  );

CREATE TABLE ap_pending_outgoing_follows (
    id TEXT PRIMARY KEY,
    ward_slug TEXT NOT NULL,
    target_uri TEXT NOT NULL,
    target_inbox TEXT,
    target_name TEXT,
    target_handle TEXT,
    target_icon TEXT,
    quorum TEXT DEFAULT 'any',
    status TEXT DEFAULT 'pending',
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
  );

CREATE UNIQUE INDEX idx_ap_outgoing_follows_target
           ON ap_pending_outgoing_follows(ward_slug, target_uri);

CREATE TABLE ap_guardian_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
  );

CREATE INDEX idx_ap_guardian_events_slug ON ap_guardian_events(slug, id DESC);

CREATE TABLE ap_outgoing_follow_approvals (
    follow_id TEXT NOT NULL,
    guardian_uri TEXT NOT NULL,
    decision TEXT NOT NULL,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (follow_id, guardian_uri)
  );

CREATE TABLE ap_follow_reviews (
    id TEXT NOT NULL,
    guardian_slug TEXT NOT NULL,
    ward_uri TEXT NOT NULL,
    ward_inbox TEXT,
    follower_uri TEXT NOT NULL,
    follower_handle TEXT,
    follower_icon TEXT,
    follow_json TEXT,
    status TEXT DEFAULT 'pending',
    created_at TEXT DEFAULT CURRENT_TIMESTAMP, direction TEXT DEFAULT 'incoming', target_uri TEXT, target_handle TEXT,
    PRIMARY KEY (guardian_slug, id)
  );

CREATE TABLE app_settings (
      key TEXT PRIMARY KEY,
      value TEXT,
      updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE stat_daily (
      site_id TEXT NOT NULL,
      day TEXT NOT NULL,
      pageviews INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (site_id, day)
    );

CREATE TABLE stat_visitor_day (
      site_id TEXT NOT NULL,
      day TEXT NOT NULL,
      visitor_hash TEXT NOT NULL,
      PRIMARY KEY (site_id, day, visitor_hash)
    );

CREATE INDEX idx_stat_visitor_day ON stat_visitor_day(site_id, day);

CREATE TABLE stat_referrer (
      site_id TEXT NOT NULL,
      host TEXT NOT NULL,
      count INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (site_id, host)
    );

CREATE TABLE subscribers (
      id TEXT PRIMARY KEY,
      site_id TEXT NOT NULL,
      email TEXT NOT NULL,
      status TEXT NOT NULL DEFAULT 'pending',
      source TEXT DEFAULT 'widget',
      token TEXT NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      confirmed_at DATETIME,
      UNIQUE(site_id, email)
    );

CREATE INDEX idx_subscribers_site_status ON subscribers(site_id, status);

CREATE TABLE newsletters (
      id TEXT PRIMARY KEY,
      site_id TEXT NOT NULL,
      subject TEXT NOT NULL,
      body TEXT NOT NULL,
      sent_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      recipient_count INTEGER DEFAULT 0
    );

CREATE TABLE shows (
      id TEXT PRIMARY KEY,
      site_id TEXT NOT NULL,
      date TEXT NOT NULL,
      time TEXT,
      city TEXT NOT NULL,
      venue TEXT,
      country TEXT,
      ticket_url TEXT,
      notes TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE INDEX idx_shows_site_date ON shows(site_id, date);

CREATE TABLE link_clicks (
      site_id TEXT NOT NULL,
      url TEXT NOT NULL,
      clicks INTEGER DEFAULT 0,
      updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (site_id, url)
    );

CREATE TABLE ap_keys (
      slug TEXT PRIMARY KEY,
      public_pem TEXT NOT NULL,
      private_pem TEXT NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE ap_library_followers (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,
      actor_uri TEXT NOT NULL,
      inbox TEXT,
      shared_inbox TEXT,
      name TEXT,
      handle TEXT,
      icon TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      last_delivery_at DATETIME,
      last_error_at DATETIME,
      UNIQUE (slug, actor_uri)
    );

CREATE TABLE ap_door_subscribers (
      slug TEXT NOT NULL,
      actor_uri TEXT NOT NULL,
      inbox TEXT,
      shared_inbox TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE (slug, actor_uri)
    );

CREATE TABLE ap_door_follows (
      slug TEXT NOT NULL,
      friend_uri TEXT NOT NULL,
      door_id TEXT,
      inbox TEXT,
      follow_id TEXT,
      status TEXT NOT NULL DEFAULT 'none',
      checked_at DATETIME,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE (slug, friend_uri)
    );

CREATE TABLE identity_proof_clients (
      slug TEXT NOT NULL,
      subject TEXT NOT NULL,
      client_id TEXT NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (slug, subject)
    );

CREATE TABLE owa_tokens (
      token TEXT PRIMARY KEY,
      actor_uri TEXT NOT NULL,
      created_at INTEGER NOT NULL          -- ms sinds epoch
    );

CREATE INDEX idx_owa_tokens_created ON owa_tokens(created_at);

CREATE TABLE ap_followers (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,
      actor_uri TEXT NOT NULL,
      inbox TEXT,
      shared_inbox TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP, last_delivery_at DATETIME, last_error_at DATETIME, gate_approved INTEGER DEFAULT 0, name TEXT, handle TEXT, icon TEXT, display_at DATETIME,
      UNIQUE(slug, actor_uri)
    );

CREATE INDEX idx_ap_followers_slug ON ap_followers(slug);

CREATE TABLE ap_interactions (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      kind TEXT NOT NULL,                   -- 'reply' | 'like' | 'announce'
      post_id TEXT NOT NULL,
      object_uri TEXT NOT NULL DEFAULT '',  -- remote note id (reply) or '' (like/announce)
      actor_uri TEXT NOT NULL,
      actor_name TEXT,
      actor_handle TEXT,
      actor_url TEXT,
      actor_icon TEXT,
      content TEXT,                         -- sanitized HTML (reply)
      published TEXT,
      parent_uri TEXT,                      -- the note this reply replies to (for nesting)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP, acted_boost INTEGER DEFAULT 0, acted_like INTEGER DEFAULT 0, visibility TEXT DEFAULT 'public', emoji_json TEXT, actor_emoji_json TEXT, media_json TEXT, quote_json TEXT, embed_json TEXT,
      UNIQUE(kind, post_id, actor_uri, object_uri)
    );

CREATE INDEX idx_ap_inter_post ON ap_interactions(post_id, kind);

CREATE TABLE ap_rejected_objects (
      object_uri TEXT PRIMARY KEY,
      post_id TEXT,
      reason TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE oauth_clients (
      client_id TEXT PRIMARY KEY,
      client_name TEXT,
      redirect_uris TEXT NOT NULL,        -- JSON array
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE oauth_codes (
      code TEXT PRIMARY KEY,
      client_id TEXT NOT NULL,
      user_id TEXT NOT NULL,
      site_slug TEXT NOT NULL,
      redirect_uri TEXT NOT NULL,
      code_challenge TEXT,                -- PKCE S256 (verplicht voor public clients)
      scope TEXT,
      expires_at DATETIME NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE oauth_tokens (
      token_hash TEXT PRIMARY KEY,        -- sha256(bearer); het token zelf slaan we nooit op
      client_id TEXT NOT NULL,
      user_id TEXT NOT NULL,
      site_slug TEXT NOT NULL,
      scope TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      last_used_at DATETIME
    );

CREATE TABLE paid_patreon (
      site_id TEXT PRIMARY KEY,
      client_id TEXT,
      client_secret_enc TEXT,
      campaign_id TEXT,
      access_token_enc TEXT,
      refresh_token_enc TEXT,
      token_exp INTEGER,               -- unix seconds
      default_min_cents INTEGER DEFAULT 0,
      updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
    , patreon_url TEXT);

CREATE TABLE paid_entitlements (
      credential_id TEXT PRIMARY KEY,   -- WebAuthn credential id (opaque, base64url)
      site_id TEXT NOT NULL,
      public_key TEXT NOT NULL,         -- COSE public key, base64url
      counter INTEGER DEFAULT 0,
      transports TEXT,
      min_cents INTEGER DEFAULT 0,      -- the amount proven at link time
      expires_at INTEGER NOT NULL,      -- unix seconds; re-link after
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE push_subscriptions (
      endpoint TEXT PRIMARY KEY,       -- push-service URL for this device
      user_id TEXT NOT NULL,
      p256dh TEXT NOT NULL,            -- client public key
      auth TEXT NOT NULL,              -- client auth secret
      alert_types TEXT,                -- JSON {follow,reply,like,boost,dm}
      ua_label TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      last_ok_at DATETIME
    );

CREATE TABLE ap_outbox (
      id TEXT PRIMARY KEY,            -- note path segment (uuid) → /ap/notes/<id>
      site_slug TEXT NOT NULL,
      post_id TEXT NOT NULL,
      post_slug TEXT,
      in_reply_to TEXT,               -- remote status uri we reply to
      to_actor TEXT,                  -- remote actor uri (mentioned)
      to_handle TEXT,
      content TEXT NOT NULL,          -- sanitized HTML of our reply
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    , language TEXT, attachments TEXT, visibility TEXT, to_actors TEXT, reached TEXT, help_request INTEGER, wave INTEGER, away_until INTEGER, emoji_story_json TEXT, conv TEXT, context TEXT);

CREATE INDEX idx_ap_outbox_post ON ap_outbox(post_id);

CREATE TABLE ap_my_reactions (
      site_slug TEXT NOT NULL,
      target_uri TEXT NOT NULL,
      kind TEXT NOT NULL,             -- 'like' | 'boost'
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(site_slug, target_uri, kind)
    );

CREATE TABLE ap_sent_reactions (
    site_slug TEXT NOT NULL,
    target_uri TEXT NOT NULL,
    kind TEXT NOT NULL,               -- 'like' | 'boost'
    activity_id TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (site_slug, target_uri, kind)
  );

CREATE TABLE ap_following (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,            -- our site that follows
      actor_uri TEXT NOT NULL,       -- the followed account's actor id
      handle TEXT, name TEXT, icon TEXT, url TEXT,
      inbox TEXT,                    -- their inbox (for Create delivery / Undo)
      follow_id TEXT,                -- the Follow activity id we sent (Accept matching)
      status TEXT DEFAULT 'pending', -- pending | accepted
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP, auto_boost INTEGER DEFAULT 0, display_at DATETIME,
      UNIQUE(slug, actor_uri)
    );

CREATE TABLE ap_seen_notes (
      uri TEXT PRIMARY KEY,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE INDEX idx_ap_seen_notes_age ON ap_seen_notes(created_at);

CREATE TABLE ap_timeline (
      id TEXT NOT NULL,              -- the remote note's AP id
      slug TEXT NOT NULL,            -- whose home timeline (our site)
      author_uri TEXT, author_name TEXT, author_handle TEXT, author_icon TEXT, author_url TEXT,
      content TEXT, url TEXT, published TEXT, media_json TEXT,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP, boosted INTEGER DEFAULT 0, liked INTEGER DEFAULT 0, nsfw INTEGER DEFAULT 0, cw TEXT, visibility TEXT, emoji_json TEXT, link_json TEXT, quote_json TEXT, embed_json TEXT, author_emoji_json TEXT, reblog_emoji_json TEXT, reblog_name TEXT, reblog_handle TEXT, reblog_icon TEXT, poll_json TEXT, has_guardians INTEGER,
      UNIQUE(slug, id)
    );

CREATE INDEX idx_ap_timeline_slug ON ap_timeline(slug, published);

CREATE INDEX idx_ap_timeline_url ON ap_timeline(slug, url);

CREATE TABLE ap_migration (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,          -- onze site, de DOELkant van de verhuizing
      origin TEXT NOT NULL,        -- object-URI op de broninstantie
      target TEXT NOT NULL,        -- de URI die het object hier kreeg
      source_actor TEXT NOT NULL DEFAULT '',
      is_public INTEGER NOT NULL DEFAULT 1,   -- niet-publieke items horen niet in een publieke pagina
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(slug, origin)
    );

CREATE INDEX idx_ap_migration_slug ON ap_migration(slug, id DESC);

CREATE TABLE ap_moves (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,
      move_id TEXT NOT NULL,       -- id van de Move-activity, tevens dedup-sleutel
      source_actor TEXT NOT NULL,
      target_actor TEXT NOT NULL,
      activity_json TEXT NOT NULL,
      actor_json TEXT,             -- inline kopie van het bron-actordocument
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(slug, move_id)
    );

CREATE TABLE ap_blocks (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,          -- our site that set the block
      target TEXT NOT NULL,        -- actor URI (actor block) or domain (domain block)
      kind TEXT NOT NULL,          -- 'actor' | 'domain'
      label TEXT,                  -- display (@handle or domain)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(slug, target)
    );

CREATE INDEX idx_ap_blocks_target ON ap_blocks(target);

CREATE TABLE ap_guardianships (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,          -- our local site in this relation (guardianship module)
      role TEXT NOT NULL,          -- 'guardian' (slug guards other) | 'ward' (other guards slug)
      other_uri TEXT NOT NULL,     -- the counterpart actor URI (local or remote)
      other_handle TEXT,           -- cached @user@host for display
      status TEXT NOT NULL,        -- 'offered' (legacy) | 'accepted'
      offer_id TEXT,               -- the Offer activity id (FEP-633c section 3)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(slug, role, other_uri)
    );

CREATE INDEX idx_ap_guardianships_slug ON ap_guardianships(slug, role, status);

CREATE TABLE ap_guardian_offers (
      offer_id TEXT NOT NULL,      -- the Offer activity id (minted by the candidate)
      slug TEXT NOT NULL,          -- the local site tracking this handshake (each party keeps its own copy)
      ward_uri TEXT NOT NULL,      -- the ward-to-be
      candidate_uri TEXT NOT NULL, -- the guardian-candidate (fixed initiator)
      existing_guardians TEXT NOT NULL DEFAULT '[]',  -- JSON array of the ward's current guardian URIs
      status TEXT NOT NULL DEFAULT 'pending',         -- 'pending' | 'committed' | 'void'
      handle TEXT,                 -- the escalation handle returned at commit (section 6)
      ward_handle TEXT,            -- cached @ward@host for display
      candidate_handle TEXT,       -- cached @candidate@host for display
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (slug, offer_id)
    );

CREATE INDEX idx_ap_guardian_offers_slug ON ap_guardian_offers(slug, status);

CREATE TABLE ap_guardian_offer_accepts (
      offer_id TEXT NOT NULL,      -- FK to ap_guardian_offers
      slug TEXT NOT NULL,          -- the local site's copy of the tally
      party_uri TEXT NOT NULL,     -- the party who accepted (ward | candidate | an existing guardian)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (slug, offer_id, party_uri)
    );

CREATE TABLE ap_gated_offers (
      offer_id TEXT PRIMARY KEY,
      slug TEXT NOT NULL,          -- the ward, on this server
      feature TEXT NOT NULL,
      value INTEGER NOT NULL,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    , proposer TEXT);

CREATE TABLE ap_gated_reviews (
      id TEXT NOT NULL,            -- the offer id, as minted by the proposer
      guardian_slug TEXT NOT NULL, -- us, one of the ward's guardians
      ward_uri TEXT NOT NULL,
      ward_inbox TEXT,
      proposer TEXT,               -- who opened it (for display)
      feature TEXT NOT NULL,
      value INTEGER NOT NULL,
      created_at TEXT DEFAULT CURRENT_TIMESTAMP, decisive INTEGER,
      PRIMARY KEY (guardian_slug, id)
    );

CREATE TABLE ap_gated_sent (
      offer_id TEXT PRIMARY KEY,   -- as minted by us, the proposer
      guardian_slug TEXT NOT NULL, -- us
      ward_uri TEXT NOT NULL,
      feature TEXT NOT NULL,
      value INTEGER NOT NULL,      -- what we proposed
      status TEXT NOT NULL DEFAULT 'open',  -- 'open' | 'accepted' | 'rejected'
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE ap_gated_votes (
      slug TEXT NOT NULL,          -- the WARD, on this server
      feature TEXT NOT NULL,       -- e.g. 'shaer:externalEmbeds'
      guardian_uri TEXT NOT NULL,  -- who answered (must be a committed guardian)
      value INTEGER NOT NULL,      -- the value they voted for (0/1)
      opened_at DATETIME NOT NULL, -- when this decision opened (the window start)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (slug, feature, guardian_uri)
    );

CREATE TABLE ap_guardian_attention (
      ward_slug TEXT NOT NULL,
      guardian_uri TEXT NOT NULL,
      state TEXT NOT NULL DEFAULT 'active',  -- 'active' | 'away' | 'dormant'
      away_until INTEGER,                    -- epoch ms while declared away
      PRIMARY KEY (ward_slug, guardian_uri)
    );

CREATE TABLE ap_attention_requests (
      ward_slug TEXT NOT NULL,
      guardian_uri TEXT NOT NULL,
      request_id TEXT NOT NULL,
      asked_at INTEGER NOT NULL,             -- epoch ms
      PRIMARY KEY (ward_slug, guardian_uri, request_id)
    );

CREATE TABLE ap_lapses (
      id TEXT PRIMARY KEY,
      ward_slug TEXT NOT NULL,
      ward_uri TEXT NOT NULL,
      target_uri TEXT NOT NULL,
      opened_by TEXT NOT NULL,
      set_json TEXT NOT NULL,                -- the available set at open, target excluded
      accepts_json TEXT NOT NULL DEFAULT '[]',
      rejects_json TEXT NOT NULL DEFAULT '[]',
      opened_at INTEGER NOT NULL,            -- epoch ms
      window_ms INTEGER NOT NULL,
      cancelled INTEGER NOT NULL DEFAULT 0,
      applied INTEGER NOT NULL DEFAULT 0,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE TABLE ap_delivery (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,          -- our site/actor that signs the delivery
      inbox TEXT NOT NULL,         -- recipient inbox URL
      body TEXT NOT NULL,          -- the activity JSON to POST
      attempts INTEGER NOT NULL DEFAULT 0,
      next_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    , host TEXT, tried INTEGER DEFAULT 1);

CREATE INDEX idx_ap_delivery_due ON ap_delivery(next_at);

CREATE TABLE poll_votes (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      post_id INTEGER NOT NULL,     -- our local poll post (posts.id)
      actor_uri TEXT NOT NULL,      -- the remote voter's AP actor URI
      choice TEXT NOT NULL,         -- the chosen option's name (matches poll_json options[].name)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
      UNIQUE(post_id, actor_uri, choice)
    );

CREATE INDEX idx_poll_votes_post ON poll_votes(post_id);

CREATE TABLE ap_mentions (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,           -- our mentioned site/actor
      object_uri TEXT NOT NULL,     -- the remote note that mentions us
      note_url TEXT,                -- its human URL (open/interact)
      actor_uri TEXT, actor_name TEXT, actor_handle TEXT, actor_icon TEXT, actor_url TEXT,
      content TEXT,                 -- sanitized HTML snippet of the mentioning note
      published TEXT,
      in_reply_to TEXT,             -- de note waarop dit een antwoord is (AS2 inReplyTo)
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP, help_request INTEGER, wave INTEGER, has_guardians INTEGER, emoji_json TEXT, actor_emoji_json TEXT, media_json TEXT, quote_json TEXT, embed_json TEXT, visibility TEXT, conv TEXT, participants TEXT, context TEXT,
      UNIQUE(slug, object_uri)
    );

CREATE INDEX idx_ap_mentions_slug ON ap_mentions(slug, created_at);

CREATE TABLE ap_reports (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      slug TEXT NOT NULL,           -- our site the report is about (its owner moderates)
      actor_uri TEXT,               -- the reporter's actor URI
      actor_name TEXT, actor_handle TEXT, actor_icon TEXT,
      content TEXT,                 -- the reason (plain text)
      objects TEXT,                 -- JSON array of reported object URIs (our actor + statuses)
      seen INTEGER DEFAULT 0,
      created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    );

CREATE INDEX idx_ap_reports_slug ON ap_reports(slug, created_at);

CREATE TABLE pap_moderation_actions (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      report_id INTEGER NOT NULL,
      post_id TEXT NOT NULL,
      slug TEXT NOT NULL,
      moderator_id TEXT NOT NULL,
      action TEXT NOT NULL,
      created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
    );

CREATE INDEX idx_pap_moderation_post ON pap_moderation_actions(slug, post_id, id);

CREATE TABLE pap_audit_events (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      actor_id TEXT NOT NULL,
      actor_name TEXT,
      action TEXT NOT NULL,
      target_id TEXT NOT NULL,
      target_name TEXT NOT NULL,
      report_id INTEGER,
      moderation_action_id INTEGER UNIQUE,
      created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
    );

CREATE INDEX idx_ap_delivery_inbox ON ap_delivery(inbox, id);

CREATE INDEX idx_ap_delivery_host ON ap_delivery(host);

CREATE TABLE ap_help_state (
    note_uri TEXT NOT NULL,
    guardian_uri TEXT NOT NULL,
    kind TEXT NOT NULL,                 -- pickup | handled
    guardian_handle TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (note_uri, guardian_uri, kind)
  );

CREATE INDEX idx_ap_help_state_note ON ap_help_state(note_uri);

CREATE TABLE ap_gate_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL,                 -- de guardian die hem ontving
    ward_uri TEXT NOT NULL,
    feature TEXT NOT NULL,
    note_uri TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,
    handled_at TEXT,
    UNIQUE (slug, ward_uri, feature, handled_at)
  );

CREATE INDEX idx_ap_gate_requests_slug ON ap_gate_requests(slug, handled_at);

CREATE TABLE ap_read_markers (
        slug TEXT NOT NULL,
        other TEXT NOT NULL,          -- de tegenpartij (actor uri)
        cursor TEXT NOT NULL,
        at DATETIME DEFAULT CURRENT_TIMESTAMP,
        PRIMARY KEY (slug, other)
      );

CREATE TABLE ap_thread_read_markers (
        slug TEXT NOT NULL,
        thread_key TEXT NOT NULL,
        seen_at INTEGER NOT NULL,
        seen_id INTEGER NOT NULL,
        PRIMARY KEY (slug, thread_key)
      );

CREATE TABLE ap_feed_state (
        slug TEXT NOT NULL,
        object_uri TEXT NOT NULL,
        rev INTEGER NOT NULL,
        kind TEXT NOT NULL,             -- new | updated | deleted
        at DATETIME DEFAULT CURRENT_TIMESTAMP,
        PRIMARY KEY (slug, object_uri)
      );

CREATE INDEX idx_ap_feed_state_rev ON ap_feed_state(slug, rev);

CREATE TABLE ap_feed_rev (n INTEGER NOT NULL);

CREATE TRIGGER trg_feed_tl_ins AFTER INSERT ON ap_timeline BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.slug, NEW.id, (SELECT n FROM ap_feed_rev), 'new')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_tl_upd AFTER UPDATE OF content, media_json, nsfw, cw, url, poll_json, quote_json, embed_json ON ap_timeline BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.slug, NEW.id, (SELECT n FROM ap_feed_rev), 'updated')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_tl_del AFTER DELETE ON ap_timeline BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (OLD.slug, OLD.id, (SELECT n FROM ap_feed_rev), 'deleted')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_mn_ins AFTER INSERT ON ap_mentions BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.slug, NEW.object_uri, (SELECT n FROM ap_feed_rev), 'new')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_mn_upd AFTER UPDATE OF content, media_json, quote_json, embed_json ON ap_mentions BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.slug, NEW.object_uri, (SELECT n FROM ap_feed_rev), 'updated')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_mn_del AFTER DELETE ON ap_mentions BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (OLD.slug, OLD.object_uri, (SELECT n FROM ap_feed_rev), 'deleted')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ob_ins AFTER INSERT ON ap_outbox BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.site_slug, NEW.id, (SELECT n FROM ap_feed_rev), 'new')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ob_upd AFTER UPDATE OF content, attachments ON ap_outbox BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (NEW.site_slug, NEW.id, (SELECT n FROM ap_feed_rev), 'updated')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ob_del AFTER DELETE ON ap_outbox BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          VALUES (OLD.site_slug, OLD.id, (SELECT n FROM ap_feed_rev), 'deleted')
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ia_ins AFTER INSERT ON ap_interactions WHEN NEW.kind = 'reply' BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          
          SELECT s.slug, NEW.object_uri, (SELECT n FROM ap_feed_rev), 'new'
            FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = NEW.post_id
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ia_upd AFTER UPDATE OF content, media_json, quote_json, embed_json ON ap_interactions WHEN NEW.kind = 'reply' BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          
          SELECT s.slug, NEW.object_uri, (SELECT n FROM ap_feed_rev), 'updated'
            FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = NEW.post_id
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TRIGGER trg_feed_ia_del AFTER DELETE ON ap_interactions WHEN OLD.kind = 'reply' BEGIN
        UPDATE ap_feed_rev SET n = n + 1;
        INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
          
          SELECT s.slug, OLD.object_uri, (SELECT n FROM ap_feed_rev), 'deleted'
            FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = OLD.post_id
          ON CONFLICT(slug, object_uri) DO UPDATE
            SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
      END;

CREATE TABLE live_revisions (topic TEXT PRIMARY KEY, rev INTEGER NOT NULL);

CREATE TABLE live_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    topic TEXT NOT NULL,
    kind TEXT NOT NULL,
    ref TEXT,
    author TEXT,
    media TEXT,
    at INTEGER NOT NULL DEFAULT (unixepoch())
  );

CREATE INDEX idx_live_events_topic ON live_events(topic, seq);

CREATE TRIGGER live_event_timeline_INSERT AFTER INSERT ON ap_timeline BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || NEW.slug, 'post', NEW.id, NEW.author_uri, (SELECT group_concat(DISTINCT substr(m.value ->> '$.type', 1, instr(m.value ->> '$.type', '/') - 1))
  FROM json_each(CASE WHEN json_valid(NEW.media_json) THEN NEW.media_json ELSE '[]' END) m
  WHERE m.type = 'object' AND instr(m.value ->> '$.type', '/') > 1));
    END;

CREATE TRIGGER live_event_timeline_UPDATE AFTER UPDATE ON ap_timeline BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || NEW.slug, 'change', NEW.id, NULL, NULL);
    END;

CREATE TRIGGER live_event_timeline_DELETE AFTER DELETE ON ap_timeline BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || OLD.slug, 'remove', OLD.id, NULL, NULL);
    END;

CREATE TRIGGER live_event_reaction_INSERT AFTER INSERT ON ap_my_reactions BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || NEW.site_slug, 'reaction', NEW.target_uri, NULL, NULL);
    END;

CREATE TRIGGER live_event_reaction_UPDATE AFTER UPDATE ON ap_my_reactions BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || NEW.site_slug, 'reaction', NEW.target_uri, NULL, NULL);
    END;

CREATE TRIGGER live_event_reaction_DELETE AFTER DELETE ON ap_my_reactions BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ('dashboard-feed:' || OLD.site_slug, 'reaction', OLD.target_uri, NULL, NULL);
    END;

CREATE TRIGGER live_reader_INSERT AFTER INSERT ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || NEW.site_id, 1 WHERE NEW.status = 'published' AND coalesce(NEW.ap_visibility, '') <> 'direct'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_reader_UPDATE AFTER UPDATE OF site_id, slug, title, content, excerpt, status, pinned, published_at, cover_image_url, cover_video_url, cover_alt, ap_visibility, fan_only, paid, paid_min_cents, nsfw, content_warning, type, tags ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || NEW.site_id, 1 WHERE NEW.status = 'published' AND coalesce(NEW.ap_visibility, '') <> 'direct'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || OLD.site_id, 1 WHERE (OLD.status = 'published' AND coalesce(OLD.ap_visibility, '') <> 'direct') AND
      (NOT (NEW.status = 'published' AND coalesce(NEW.ap_visibility, '') <> 'direct') OR 'reader:' || OLD.site_id IS NOT 'reader:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_reader_DELETE AFTER DELETE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || OLD.site_id, 1 WHERE OLD.status = 'published' AND coalesce(OLD.ap_visibility, '') <> 'direct'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_reader_responses_INSERT AFTER INSERT ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE coalesce(NEW.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = NEW.post_id AND p.status = 'published' AND coalesce(p.ap_visibility, '') <> 'direct')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_reader_responses_UPDATE AFTER UPDATE OF content, media_json, visibility ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE coalesce(NEW.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = NEW.post_id AND p.status = 'published' AND coalesce(p.ap_visibility, '') <> 'direct')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE (coalesce(OLD.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = OLD.post_id AND p.status = 'published' AND coalesce(p.ap_visibility, '') <> 'direct')) AND
      (NOT (coalesce(NEW.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = NEW.post_id AND p.status = 'published' AND coalesce(p.ap_visibility, '') <> 'direct')) OR 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_reader_responses_DELETE AFTER DELETE ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'reader:' || (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE coalesce(OLD.visibility, 'public') IN ('public', 'quiet') AND EXISTS (
      SELECT 1 FROM posts p WHERE p.id = OLD.post_id AND p.status = 'published' AND coalesce(p.ap_visibility, '') <> 'direct')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_inbox_responses_INSERT AFTER INSERT ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_inbox_responses_UPDATE AFTER UPDATE ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE ((SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT NULL) AND
      (NOT ((SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL) OR 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_inbox_responses_DELETE AFTER DELETE ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_feed_state_INSERT AFTER INSERT ON ap_feed_state BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_feed_state_UPDATE AFTER UPDATE ON ap_feed_state BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_feed_state_DELETE AFTER DELETE ON ap_feed_state BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_following_INSERT AFTER INSERT ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_following_UPDATE AFTER UPDATE ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_following_DELETE AFTER DELETE ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_followers_INSERT AFTER INSERT ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_followers_UPDATE AFTER UPDATE ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_followers_DELETE AFTER DELETE ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_blocks_INSERT AFTER INSERT ON ap_blocks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_blocks_UPDATE AFTER UPDATE ON ap_blocks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_blocks_DELETE AFTER DELETE ON ap_blocks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_read_markers_INSERT AFTER INSERT ON ap_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_read_markers_UPDATE AFTER UPDATE ON ap_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_read_markers_DELETE AFTER DELETE ON ap_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_guardian_offers_INSERT AFTER INSERT ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_guardian_offers_UPDATE AFTER UPDATE ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_guardian_offers_DELETE AFTER DELETE ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_guardianships_INSERT AFTER INSERT ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_ap_guardianships_UPDATE AFTER UPDATE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_ap_guardianships_DELETE AFTER DELETE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_reactions_INSERT AFTER INSERT ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_reactions_UPDATE AFTER UPDATE ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.site_slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.site_slug IS NOT 'fediverse:' || NEW.site_slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_reactions_DELETE AFTER DELETE ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_notif_seen_INSERT AFTER INSERT ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || substr(NEW.key, 17), 1 WHERE NEW.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_notif_seen_UPDATE AFTER UPDATE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || substr(NEW.key, 17), 1 WHERE NEW.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || substr(OLD.key, 17), 1 WHERE (OLD.key GLOB 'fedi_notif_seen:*') AND
      (NOT (NEW.key GLOB 'fedi_notif_seen:*') OR 'fediverse:' || substr(OLD.key, 17) IS NOT 'fediverse:' || substr(NEW.key, 17))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_notif_seen_DELETE AFTER DELETE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || substr(OLD.key, 17), 1 WHERE OLD.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_thread_seen_INSERT AFTER INSERT ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_thread_seen_UPDATE AFTER UPDATE ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'fediverse:' || OLD.slug IS NOT 'fediverse:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_thread_seen_DELETE AFTER DELETE ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'fediverse:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_feed_INSERT AFTER INSERT ON ap_timeline BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_feed_UPDATE AFTER UPDATE ON ap_timeline BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-feed:' || OLD.slug IS NOT 'dashboard-feed:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_feed_DELETE AFTER DELETE ON ap_timeline BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_reactions_INSERT AFTER INSERT ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_reactions_UPDATE AFTER UPDATE ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || OLD.site_slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-feed:' || OLD.site_slug IS NOT 'dashboard-feed:' || NEW.site_slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_reactions_DELETE AFTER DELETE ON ap_my_reactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-feed:' || OLD.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_following_INSERT AFTER INSERT ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_following_UPDATE AFTER UPDATE OF slug, actor_uri, name, handle, icon, status ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_following_DELETE AFTER DELETE ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_followers_INSERT AFTER INSERT ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_followers_UPDATE AFTER UPDATE OF slug, actor_uri, name, handle, icon ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_followers_DELETE AFTER DELETE ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_connect_cirkel_UPDATE AFTER UPDATE OF auto_boost, url ON ap_following BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_connect_delivery_UPDATE AFTER UPDATE OF last_delivery_at, last_error_at ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_connect_requests_INSERT AFTER INSERT ON ap_pending_follows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.ward_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_connect_requests_UPDATE AFTER UPDATE ON ap_pending_follows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.ward_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.ward_slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.ward_slug IS NOT 'dashboard-contacts:' || NEW.ward_slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_connect_requests_DELETE AFTER DELETE ON ap_pending_follows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.ward_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_connect_guardians_INSERT AFTER INSERT ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_connect_guardians_UPDATE AFTER UPDATE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_connect_guardians_DELETE AFTER DELETE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_connect_settings_UPDATE AFTER UPDATE OF approve_followers, moved_to, hub_invite_until ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-contacts:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-contacts:' || OLD.slug IS NOT 'dashboard-contacts:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_new_followers_INSERT AFTER INSERT ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_new_followers_UPDATE AFTER UPDATE OF slug, actor_uri, created_at ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_new_followers_DELETE AFTER DELETE ON ap_followers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_mentions_INSERT AFTER INSERT ON ap_mentions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_mentions_UPDATE AFTER UPDATE ON ap_mentions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_ap_mentions_DELETE AFTER DELETE ON ap_mentions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_reports_INSERT AFTER INSERT ON ap_reports BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_reports_UPDATE AFTER UPDATE ON ap_reports BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_ap_reports_DELETE AFTER DELETE ON ap_reports BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offers_INSERT AFTER INSERT ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offers_UPDATE AFTER UPDATE ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offers_DELETE AFTER DELETE ON ap_guardian_offers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offer_accepts_INSERT AFTER INSERT ON ap_guardian_offer_accepts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offer_accepts_UPDATE AFTER UPDATE ON ap_guardian_offer_accepts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_ap_guardian_offer_accepts_DELETE AFTER DELETE ON ap_guardian_offer_accepts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardianships_INSERT AFTER INSERT ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_ap_guardianships_UPDATE AFTER UPDATE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_ap_guardianships_DELETE AFTER DELETE ON ap_guardianships BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_sent_INSERT AFTER INSERT ON ap_outbox BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_sent_UPDATE AFTER UPDATE ON ap_outbox BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.site_slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.site_slug IS NOT 'dashboard-messages:' || NEW.site_slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_sent_DELETE AFTER DELETE ON ap_outbox BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.site_slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_replies_INSERT AFTER INSERT ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_replies_UPDATE AFTER UPDATE ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE ((SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT NULL) AND
      (NOT ((SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id) IS NOT NULL) OR 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = NEW.post_id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_replies_DELETE AFTER DELETE ON ap_interactions BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT s.slug FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id), 1 WHERE (SELECT s.id FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = OLD.post_id) IS NOT NULL
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_seen_INSERT AFTER INSERT ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || substr(NEW.key, 17), 1 WHERE NEW.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_seen_UPDATE AFTER UPDATE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || substr(NEW.key, 17), 1 WHERE NEW.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || substr(OLD.key, 17), 1 WHERE (OLD.key GLOB 'fedi_notif_seen:*') AND
      (NOT (NEW.key GLOB 'fedi_notif_seen:*') OR 'dashboard-messages:' || substr(OLD.key, 17) IS NOT 'dashboard-messages:' || substr(NEW.key, 17))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_seen_DELETE AFTER DELETE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || substr(OLD.key, 17), 1 WHERE OLD.key GLOB 'fedi_notif_seen:*'
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_thread_seen_INSERT AFTER INSERT ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_thread_seen_UPDATE AFTER UPDATE ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || NEW.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE (1) AND
      (NOT (1) OR 'dashboard-messages:' || OLD.slug IS NOT 'dashboard-messages:' || NEW.slug)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_thread_seen_DELETE AFTER DELETE ON ap_thread_read_markers BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || OLD.slug, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_post_links_INSERT AFTER INSERT ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = NEW.site_id), 1 WHERE (SELECT slug FROM sites WHERE id = NEW.site_id) IS NOT NULL AND (CASE WHEN json_valid(NEW.poll_json) THEN json_extract(NEW.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = NEW.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = NEW.id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_dashboard_post_links_UPDATE AFTER UPDATE OF site_id, slug, title, poll_json ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = NEW.site_id), 1 WHERE (SELECT slug FROM sites WHERE id = NEW.site_id) IS NOT NULL AND (CASE WHEN json_valid(NEW.poll_json) THEN json_extract(NEW.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = NEW.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = NEW.id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = OLD.site_id), 1 WHERE ((SELECT slug FROM sites WHERE id = OLD.site_id) IS NOT NULL AND (CASE WHEN json_valid(OLD.poll_json) THEN json_extract(OLD.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = OLD.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = OLD.id))) AND
      (NOT ((SELECT slug FROM sites WHERE id = NEW.site_id) IS NOT NULL AND (CASE WHEN json_valid(NEW.poll_json) THEN json_extract(NEW.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = NEW.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = NEW.id))) OR 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = OLD.site_id) IS NOT 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = NEW.site_id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_dashboard_post_links_DELETE AFTER DELETE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'dashboard-messages:' || (SELECT slug FROM sites WHERE id = OLD.site_id), 1 WHERE (SELECT slug FROM sites WHERE id = OLD.site_id) IS NOT NULL AND (CASE WHEN json_valid(OLD.poll_json) THEN json_extract(OLD.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = OLD.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = OLD.id))
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_sites_INSERT AFTER INSERT ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_sites_UPDATE AFTER UPDATE ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.id IS NOT 'admin-site:' || NEW.id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_sites_DELETE AFTER DELETE ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_posts_INSERT AFTER INSERT ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_posts_UPDATE AFTER UPDATE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_posts_DELETE AFTER DELETE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_site_members_INSERT AFTER INSERT ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_site_members_UPDATE AFTER UPDATE ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_site_members_DELETE AFTER DELETE ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_audio_tracks_INSERT AFTER INSERT ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_audio_tracks_UPDATE AFTER UPDATE ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_audio_tracks_DELETE AFTER DELETE ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_playlists_INSERT AFTER INSERT ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_playlists_UPDATE AFTER UPDATE ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_playlists_DELETE AFTER DELETE ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_shows_INSERT AFTER INSERT ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_shows_UPDATE AFTER UPDATE ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_shows_DELETE AFTER DELETE ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_media_INSERT AFTER INSERT ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_site_media_UPDATE AFTER UPDATE ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || NEW.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE (1) AND
      (NOT (1) OR 'admin-site:' || OLD.site_id IS NOT 'admin-site:' || NEW.site_id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_site_media_DELETE AFTER DELETE ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin-site:' || OLD.site_id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_own_account_INSERT AFTER INSERT ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'account:' || NEW.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_own_account_UPDATE AFTER UPDATE ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'account:' || NEW.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'account:' || OLD.id, 1 WHERE (1) AND
      (NOT (1) OR 'account:' || OLD.id IS NOT 'account:' || NEW.id)
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_own_account_DELETE AFTER DELETE ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'account:' || OLD.id, 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_users_INSERT AFTER INSERT ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_users_UPDATE AFTER UPDATE ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_users_DELETE AFTER DELETE ON users BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_sites_INSERT AFTER INSERT ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_sites_UPDATE AFTER UPDATE ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_sites_DELETE AFTER DELETE ON sites BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_posts_INSERT AFTER INSERT ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_posts_UPDATE AFTER UPDATE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_posts_DELETE AFTER DELETE ON posts BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_app_settings_INSERT AFTER INSERT ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_app_settings_UPDATE AFTER UPDATE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_app_settings_DELETE AFTER DELETE ON app_settings BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_site_members_INSERT AFTER INSERT ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_site_members_UPDATE AFTER UPDATE ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_site_members_DELETE AFTER DELETE ON site_members BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_audio_tracks_INSERT AFTER INSERT ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_audio_tracks_UPDATE AFTER UPDATE ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_audio_tracks_DELETE AFTER DELETE ON audio_tracks BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_playlists_INSERT AFTER INSERT ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_playlists_UPDATE AFTER UPDATE ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_playlists_DELETE AFTER DELETE ON playlists BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_shows_INSERT AFTER INSERT ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_shows_UPDATE AFTER UPDATE ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_shows_DELETE AFTER DELETE ON shows BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_media_INSERT AFTER INSERT ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

CREATE TRIGGER live_admin_media_UPDATE AFTER UPDATE ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE (1) AND
      (NOT (1) OR 'admin' IS NOT 'admin')
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
    END;

CREATE TRIGGER live_admin_media_DELETE AFTER DELETE ON media BEGIN
      INSERT INTO live_revisions (topic, rev)
      SELECT 'admin', 1 WHERE 1
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;
      
    END;

INSERT INTO "ap_feed_rev" ("n") VALUES (0);
