MAP = {
    '#2928246e9e92': "{% set _fediQ = p.fediQueueJson|js_or('') %}{% set _fediM = p.fediMedia if (p.fediMedia is truthy) else none %}",
    '#6a4308a73721': "{% set stamp = p.published|js_or(p.created_at) %}",
    '#96e1f708a7d0': "{{ emojiName(p.reblog_name, p.reblog_emoji_json) }}",
    '#161c01953c9f': "{{ (p.author_name|js_or('?'))|slice16(1)|toUpperCase }}",
    '#62bbc26ce574': "{{ p.author_url|js_or(p.author_uri) }}",
    '#16451aec8991': "{{ emojiName(p.author_name, p.author_emoji_json) }}",
    '#a095f7629bd3': "",
    '#e8be89dff57f': "{% with nb = p, wrapTimelineImages = (dashboard is defined and (dashboard is truthy)) %}{% include \"partials/note-body.html\" %}{% endwith %}",
    '#bdede79bc926': "{% if (_fediQ is truthy) and (_fediM is truthy) %}{% set _badge = _fediM.badge|js_or('') %}{% set _tracks = _fediM.tracks if (_fediM.tracks is truthy) else [] %}",
    '#333213ac78b1': "{{ _tracks[0].index }}",
    '#779c476e5e21': "{{ _fediM.album|js_or(_fediM.title)|js_or('') }}",
    '#f2dac0c2ff9e': "{{ _fediM.album|js_or(_fediM.title)|js_or(p.author_name)|js_or('Album') }}",
    '#d9589d86450d': "{% for track in _tracks %}{% set i = loop.index0 %}",
    '#b0efbd6a0c48': "{{ i + 1 }}",
    '#c74e2dbfedb2': "{{ track.title|js_or('Track ' ~ (i + 1)) }}",
    '#38f04ea0cb4c': "{{ _badge|js_or(t('tl.hub_type_mixtape')) }}",
    '#503d53cb2f1e': "{{ _fediM.album|js_or(_fediM.title)|js_or(t('tl.hub_play_tape')) }}",
    '#b7a01c554ec1': "{% elif (_tracks|length) or (_fediM.embed is truthy) %}{% set _single = _tracks[0] if (_tracks|length) else {} %}{% set _singleIdx = _single.index if (_single.index is defined and _single.index is number) else 0 %}{% set _singleTitle = _single.title|js_or(_fediM.title)|js_or(_badge)|js_or(t('tl.hub_play')) %}{% set _singleArtist = _single.artist|js_or(_fediM.artist)|js_or(p.author_name)|js_or('') %}",
    '#76a606c841fa': "{% if (p.poll is truthy) %}{% set _pl = p.poll %}{% set _tot = _pl.options|map(attribute='count')|select('number')|sum %}{% set _voteable = (not (_pl.closed is truthy)) and (not (_pl.voted is truthy)) and (canMutate is undefined or canMutate != false) %}",
    '#92cc99580324': "{% else %}{% for o in _pl.options %}{% set _pct = (((o.count|js_or(0)) * 100 / _tot)|round|int) if (_tot is truthy) else 0 %}{% set _mine = (_pl.voted is truthy) and ((o.name in _pl.voted) if (_pl.voted is sequence and _pl.voted is not string) else (_pl.voted == o.name)) %}",
    '#c9f087722276': "{% endfor %}{% endif %}",
    '#ca399e188edc': "{{ _pl.voters if (_pl.voters is defined and _pl.voters is not none) else _tot }}",
    '#26f40ba84608': "{% with note = p.id, author = p.author_uri, liked = p.liked, boosted = p.boosted, url = p.url, mutate = (canMutate is undefined or canMutate != false) %}{% include \"partials/tl-actions.html\" %}{% endwith %}",
    ' if (track.artist && track.artist !== p.author_name) { ': "{% if (track.artist is truthy) and track.artist != p.author_name %}",
    ' if (!_fediM.mixtape && _tracks.length > 1) { ': "{% if not (_fediM.mixtape is truthy) and (_tracks|length) > 1 %}",
    ' } else if (_fediM.mixtape && _tracks.length) { ': "{% elif (_fediM.mixtape is truthy) and (_tracks|length) %}",
    "= _pl.multiple?'checkbox':'radio' ": "{{ 'checkbox' if (_pl.multiple is truthy) else 'radio' }}",
    '#d214e534d085': "{{ t('tl.hub_tracks_many', {'n': _tracks|length}) }}",
}


# Gebruik de ActivityPub-id om overlappende pagina's te kunnen ontdubbelen.
def TRANSFORM(html):
    return html.replace('<li class="tl-item"', '<li class="tl-item"{% if (dashboard is truthy) %} data-fd-note="{{ p.id }}"{% endif %}', 1)
