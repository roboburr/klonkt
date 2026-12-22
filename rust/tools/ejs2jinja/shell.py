# shell.ejs: de preamble (de eerste twee tags) staat in rust/content/src/shell.rs.
SKIP_TAGS = 2
RENAME = {
    'safeSite': 'shell_site', 'inPapManagement': 'shell_inPap', 'safeUrlBase': 'shell_urlBase',
    'safeAccent': 'shell_accent', 'lang': 'shell_lang', 'ogLocale': 'shell_ogLocale',
    '_siteTitle': 'shell_siteTitle', '_finalTitle': 'shell_title', '_socialTitle': 'shell_socialTitle',
    '_socialDescr': 'shell_socialDescr', '_socialImage': 'shell_socialImage', '_ogGenerated': 'shell_ogGenerated',
    '_canonical': 'shell_canonical', '_postAudio': 'shell_postAudio', '_embedUrl': 'shell_embedUrl',
    '_ogType': 'shell_ogType', '_jsonLd': 'shell_jsonLd', 'fediAssets': 'shell_fediAssets',
    'assetSuffix': 'shell_assetSuffix', 'MOD_V': 'shell_MOD_V',
}
MAP = {
    # Alleen de Rust-weergave kiest waar mogelijk de lokale AV1-variant.
    "- include('partials/live-styles') ": "<script defer src=\"/assets/js/rust-video-av1.js?v={{ assetVersion|js_or('1') }}\"></script>\n{% include \"partials/live-styles.html\" %}",
    "- _e((typeof palette !== 'undefined' && palette) ? palette : (safeSite.palette || 'klonkt')) ": '{{ shell_palette|attr }}',
    "- _e((typeof layoutTheme !== 'undefined' && layoutTheme) ? layoutTheme.id : 'top') ": '{{ shell_layout|attr }}',
    "= _shouldIndex ? 'index,follow' : 'noindex,nofollow' ": '{{ shell_robots }}',
    "- _e(safeUrlBase + '/feed.xml') ": "{{ (shell_urlBase ~ '/feed.xml')|attr }}",
    "- _e(safeUrlBase + '/atom.xml') ": "{{ (shell_urlBase ~ '/atom.xml')|attr }}",
    "- _e(safeUrlBase + '/manifest.webmanifest') ": "{{ (shell_urlBase ~ '/manifest.webmanifest')|attr }}",
    '- _e(_siteTitle.slice(0, 16)) ': '{{ shell_siteTitle|slice16(16)|attr }}',
    "- _e(safeSite.profile_photo || '/favicon.ico') ": "{{ shell_site.profile_photo|js_or('/favicon.ico')|attr }}",
    "\n// Fediverse/social PLAYER card for posts with audio: instead of shipping the raw\n// mp3, point at our embeddable player (/embed?post=slug) so Mastodon shows an\n// inline player that streams via the gated /audio/stream (no downloadable file).\nconst _postAudio = !!(typeof post !== 'undefined' && post\n  && typeof postHasPlayableAudio !== 'undefined' && postHasPlayableAudio\n  && typeof premiumUnlocked !== 'undefined' && premiumUnlocked);\nconst _embedUrl = _postAudio\n  ? ((typeof ogOrigin !== 'undefined' && ogOrigin ? ogOrigin : '') + safeUrlBase + '/embed?post=' + encodeURIComponent(post.slug))\n  : '';\n": '',
    "= _postAudio ? 'player' : (_socialImage ? 'summary_large_image' : 'summary') ": "{{ 'player' if shell_postAudio else ('summary_large_image' if shell_socialImage else 'summary') }}",
    "- JSON.stringify(_jsonLd) ": '{{ shell_jsonLd|raw }}',
    " if (typeof layoutSheets !== 'undefined' && layoutSheets) { layoutSheets.forEach(function (href) { ": '{% if layoutSheets is truthy %}{% for href in layoutSheets %}',
    ' }); } ': '{% endfor %}{% endif %}',
    '= safeSite.theme_override || "" ': "{{ shell_site.theme_override|js_or('') }}",
    "= (typeof palette !== 'undefined' && palette) ? palette : (safeSite.palette || 'klonkt') ": '{{ shell_palette }}',
    "= inPapManagement ? ' on-pap' : ' has-bottom-tab' ": "{{ ' on-pap' if shell_inPap else ' has-bottom-tab' }}",
    "= (typeof pageJs !== 'undefined' && pageJs) ? ' ' + pageJs : '' ": '{% if pageJs is truthy %} {{ pageJs }}{% endif %}',
    '- _e(safeSite.feed_view_default === \'grid\' ? \'grid\' : (["timeline","auto"].indexOf(safeSite.feed_alt_view) >= 0 ? safeSite.feed_alt_view : "reader")) ': '{{ shell_feedView|attr }}',
    '- _e(["timeline","auto"].indexOf(safeSite.feed_alt_view) >= 0 ? safeSite.feed_alt_view : "reader") ': '{{ shell_feedAlt|attr }}',
    '- safeSite.reader_full_page ? 1 : 0 ': '{{ shell_readerPages|raw }}',
    "- _e((typeof siteUrlBase !== 'undefined' && siteUrlBase) ? siteUrlBase : '') ": '{{ shell_urlBase|attr }}',
    "= inPapManagement ? ' pap-main' : '' ": "{{ ' pap-main' if shell_inPap else '' }}",
    " if (!(typeof bodyClass === 'string' && bodyClass.indexOf('on-auth') >= 0)) { ": "{% if not (bodyClass is string and 'on-auth' in bodyClass) %}",
}


# htmx.min.js wordt een jaar gecachet maar had geen versie, dus een nieuwe
# htmx bereikte terugkerende bezoekers nooit. In Rust krijgt hij, net als
# rust-design.css, de versie van de release. Direct erachter, binnen dezelfde
# voorwaarde (geen htmx in PAP), rust-navigation.js: de overvloeier voor
# paginawissels en het dashboard in één verzoek naar de onthouden weergave.
HTMX = '<script src="/assets/js/htmx.min.js"></script>'
RUST_HTMX = ('<script src="/assets/js/htmx.min.js?v={{ assetVersion|js_or(\'1\') }}"></script>'
             '<script defer src="/assets/js/rust-navigation.js?v={{ assetVersion|js_or(\'1\') }}"></script>')


# Een paginawissel in #pcms-main zonder de 20 ms settle-wachttijd van htmx.
# Met de view transition (rust-navigation.js) wacht het nieuwe beeld op het
# einde van de settle-fase; zolang staat het oude bevroren. De vertraging is
# voor CSS-overgangen op attributen, die midden in een view transition toch
# niet te zien zijn. Gemeten op dev: ~27 ms eerder het nieuwe beeld.
NAV_SWAP = "{ target: '#pcms-main', swap: 'innerHTML' }"
RUST_NAV_SWAP = "{ target: '#pcms-main', swap: 'innerHTML settle:0ms' }"


def TRANSFORM(html):
    assert html.count(HTMX) == 1, 'shell: htmx-tag niet gevonden'
    html = html.replace(HTMX, RUST_HTMX, 1)
    assert html.count(NAV_SWAP) == 2, 'shell: de twee navigatie-swaps niet gevonden'
    html = html.replace(NAV_SWAP, RUST_NAV_SWAP)
    return html.replace('<link rel="stylesheet" href="/assets/css/style.css?v=123">', '<link rel="stylesheet" href="/assets/css/style.css?v=123">\n<link data-rust-design rel="stylesheet" href="/assets/css/rust-design.css?v={{ assetVersion|js_or(\'1\') }}">', 1)
