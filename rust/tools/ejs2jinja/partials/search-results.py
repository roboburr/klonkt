# search-results.ejs: wat er onder de zoekbalk staat, op /search en in het
# live vak (/search/results). Zie routes/search.rs.
#
# Een opgehaald adres (remote-object, remote-actor) komt met stap 5: tot dan
# is `remote` in Rust altijd leeg, en staan die takken er alleen voor de vorm.
RENAME = {
    '_base': 'sr_base', '_results': 'sr_results', '_tracks': 'sr_tracks', '_events': 'sr_events', '_pages': 'sr_pages',
    '_remote': 'sr_remote', '_queryError': 'sr_queryError', '_mayLookup': 'sr_mayLookup', '_found': 'sr_found',
    '_kind': 'sr_kind', '_reacted': 'sr_reacted', '_siteTitle': 'sr_siteTitle', '_inPost': 'sr_inPost', '_any': 'sr_any',
}
MAP = {
    '#d1dd463a0623': (
        "{% set sr_base = siteUrlBase|js_or('') if siteUrlBase is defined else '' %}"
        "{% set sr_results = results if (results is defined and results is truthy) else [] %}"
        "{% set sr_tracks = tracks if (tracks is defined and tracks is truthy) else [] %}"
        "{% set sr_events = events if (events is defined and events is truthy) else [] %}"
        "{% set sr_pages = pages if (pages is defined and pages is truthy) else [] %}"
        "{% set sr_remote = remoteUri if (remoteUri is defined and remoteUri is truthy) else '' %}"
        "{% set sr_queryError = queryError is defined and queryError is truthy %}"
        "{% set sr_mayLookup = mayLookup is defined and mayLookup is truthy %}"
        "{% set sr_found = remote if (remote is defined and remote is truthy) else none %}"
        "{% set sr_kind = remoteKind if (remoteKind is defined and remoteKind is truthy) else none %}"
        "{% set sr_reacted = remoteReacted if (remoteReacted is defined and remoteReacted is truthy) else {'liked': false, 'boosted': false} %}"
        "{% set sr_siteTitle = siteTitle if (siteTitle is defined and siteTitle is truthy) else '' %}"
        "{% set sr_inPost = t('search.in_post') %}"
        "{% set sr_any = sr_results|length or sr_tracks|length or sr_events|length or sr_pages|length %}"
    ),
    '#2c609e1af3de': (
        "{% for tr in sr_tracks %}"
        "{% set tj = {'id': tr.id, 'url': tr.url, 'title': tr.title, 'artist': tr.artist|js_or(''), 'cover': tr.cover|js_or('')}"
        "|stringify|replace('&', '&amp;')|replace(\"'\", '&#39;')|replace('<', '&lt;') %}"
    ),
    '= ev.where || ev.date ': '{{ ev.where|js_or(ev.date) }}',
    "= [ev.date, ev.time].filter(Boolean).join(' ') ": "{{ [ev.date, ev.time]|select('truthy')|join(' ') }}",
}
