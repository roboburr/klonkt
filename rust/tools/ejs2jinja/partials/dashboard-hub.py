MAP = {
    '#b2aea8778fe1': "{{ (selectedChannel.name|js_or(selectedChannel.handle)) if (selectedChannel is truthy) else t('tl.hub_news') }}",
    '#33988c2571d1': "{% if (selectedChannel is truthy) and (selectedChannel.url is truthy) %}",
    '#c49071b4625d': "{% elif (hub is truthy) and (hub.url is truthy) %}",
    '#e601d90dc4e4': "{% set _verifiedActors = verifiedActors if (verifiedActors is defined and (verifiedActors is truthy)) else [] %}{% if (selectedChannel is truthy) %}{% set _selVerified = (selectedChannel.verified is truthy) or (selectedChannel.actor in _verifiedActors) %}",
    '#acc314c358ab': "{% else %}",
    '#7b6e67b4ae73': "{{ (selectedChannel.name|js_or('?'))|replace('@', '')|slice16(1)|toUpperCase }}",
    '#59958e8d6bb3': "{{ (selectedChannel.handle|js_or(''))|replace('@', '') }}",
    '#766cd0d9d5ba': "{% set _isFocusedPost = ((focusedPost is defined and (focusedPost is truthy)) or (hubPost is defined and (hubPost is truthy))) %}{% set _focusedUserActor = (selectedChannel.actor if (selectedChannel is truthy and selectedChannel.actor is truthy) else (focusedPost.author.url if (focusedPost is defined and (focusedPost is truthy) and (focusedPost.author is truthy) and (focusedPost.author.url is truthy)) else (actor|js_or('')))) %}{% set _fq = fq|js_or('') %}{% set _chQ = q|js_or('') %}{% if (selectedChannel is truthy) or (_isFocusedPost is truthy) %}{% set allKlonktsHref = hubFeedUrl({'actor': '', 'post': '', 'fq': '', 'hubBefore': ''}) %}{% set userKlonktsHref = hubFeedUrl({'actor': _focusedUserActor, 'post': '', 'fq': '', 'hubBefore': ''}) if (_focusedUserActor is truthy) else '' %}",
    '#5a91732ffb0e': "{% set _previewLayout = previewLayout|js_or('') %}",
    '#753165b6b508': "{% if (_fq is truthy) %}{% set _resetHref = hubFeedUrl({'fq': '', 'post': '', 'hubBefore': ''}) %}",
    '#dcf1a3530d9e': "{% elif not (hubNews.items|length) %}",
    '#1374f831a22d': "{{ t('tl.hub_search_empty') if (_fq is truthy) else t('tl.hub_empty') }}",
    '#d603bf79ae8a': "{% for item in (hubNews.items if (hubNews is truthy and hubNews.items is truthy) else []) %}{% set queueAttr = item.queueAttr|js_or('') %}{% set badge = item.badge|js_or('') %}",
    '#e534e8d63172': "{% set _authorVerified = (item.author.url is truthy) and (item.author.url in _verifiedActors) %}",
    '#b1789d2beddb': "{{ item.author.url|urlHost }}",
    '#96082c808ae6': "{% with nb = {'content': item.content|js_or(''), 'media_json': ((item.images if (item.images|length) else ([{'url': item.image}] if (item.image is truthy) else []))|json), 'nsfw': ((item.sensitive is truthy) or (item.warning is truthy)), 'cw': item.warning}, wrapTimelineImages = true %}{% include \"partials/note-body.html\" %}{% endwith %}",
    '#a44ea922993a': "{{ item.tracks[0].index }}",
    '#66ea169285f2': "{{ item.album|js_or(item.title)|js_or('') }}",
    '#9d7309a0bf7b': "{{ item.album|js_or(item.title)|js_or(item.author.name)|js_or('Album') }}",
    '#01067fdc76c7': "{% for track in item.tracks %}{% set i = loop.index0 %}",
    '#b0efbd6a0c48': "{{ i + 1 }}",
    '#c74e2dbfedb2': "{{ track.title|js_or('Track ' ~ (i + 1)) }}",
    '#4e46a0207bd6': "{% endfor %}",
    '#1fa629b01473': "{% elif (queueAttr is truthy) and (item.mixtape is truthy) and (item.tracks|length) %}",
    '#be8d4323a7d7': "{{ badge|js_or(t('tl.hub_type_mixtape')) }}",
    '#e2b8d4de7cf4': "{{ item.album|js_or(item.title)|js_or(t('tl.hub_play_tape')) }}",
    '#36e8be6850fd': "{% elif (queueAttr is truthy) and ((item.tracks|length) or (item.embed is truthy)) %}{% set single = item.tracks[0] if (item.tracks|length) else {} %}{% set singleIdx = single.index if (single.index is defined and single.index is number) else 0 %}{% set singleTitle = single.title|js_or(item.title)|js_or(badge)|js_or(t('tl.hub_play')) %}{% set singleArtist = single.artist|js_or(item.author.name)|js_or('') %}",
    '#8b23aaa350df': "{% with note = item.id, author = item.author.url, liked = item.liked, boosted = item.boosted, url = item.url, mutate = ((item.id is truthy) and (canMutate is truthy)) %}{% include \"partials/tl-actions.html\" %}{% endwith %}",
    '#c9ddd64955f1': "{% if (hubBefore is truthy) or ((hubNews is truthy) and (hubNews.before is truthy)) %}",
    '#b9a3d30de444': "{% for row in (([('', t('tl.hub_latest'))] if (hubBefore is truthy) else []) + ([(hubNews.before, t('feed.load_more'))] if ((hubNews is truthy) and (hubNews.before is truthy)) else [])) %}{% set cursor = row[0] %}{% set label = row[1] %}{% set link = hubFeedUrl({'hubBefore': cursor}) %}",
    '#b1aafbaa4ddb': "{% with pageData = {'readMore': t('tl.read_more'), 'showLess': t('tl.show_less')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
    '#41d8117252de': "{{ t('tl.hub_tracks_many', {'n': item.tracks|length}) }}",
    '#58f70823217a': "{% if (track.artist is truthy) and track.artist != item.author.name %}",
}


# HTMX neemt alleen nieuwe Hub-kaarten en de vervolgknop over uit het
# gebruikelijke fragment. De gewone navigatielinks werken ook zonder JS.
def TRANSFORM(html):
    html = html.replace('<ol class="tl-feed">', '<ol id="fd-hub-feed-list" class="tl-feed">', 1)
    start = html.index('  {% if (hubBefore is truthy) or ((hubNews is truthy) and (hubNews.before is truthy)) %}')
    end = html.index('\n  {% include "partials/tl-styles.html" %}', start)
    return html[:start] + '''  {% set _append = hubAppend is defined and (hubAppend is truthy) %}{% set _hasNext = (hubNews is truthy) and (hubNews.before is truthy) %}{% if _append or (hubBefore is truthy) or _hasNext %}
  <nav id="fd-hub-feed-pager"{% if _hasNext or (not _append and (hubBefore is truthy)) %} class="fd-hub-pagination"{% endif %}{% if _append %} data-fd-feed-appended{% endif %} aria-label="{{ t('tl.hub_title') }}">
    {% if not _append and (hubBefore is truthy) %}{% set latest = hubFeedUrl({'hubBefore': ''}) %}
      <a class="btn fd-load-more-btn" href="{{ latest }}" hx-get="{{ latest }}" hx-target="#reader-feed" hx-sync="#reader-feed:replace" hx-swap="outerHTML scroll:#hub-feed:top">{{ t('tl.hub_latest') }}</a>
    {% endif %}
    {% if _hasNext %}{% set link = hubFeedUrl({'hubBefore': hubNews.before}) %}
      <a class="btn fd-load-more-btn" data-load-more href="{{ link }}" hx-get="{{ link }}&amp;append=1"
         data-fd-feed-more hx-target="#fd-hub-feed-list" hx-swap="beforeend show:none"
         hx-select="#fd-hub-feed-list > li" hx-select-oob="#fd-hub-feed-pager" hx-sync="#reader-feed:drop"
         hx-indicator="this" hx-disabled-elt="this">{{ t('feed.load_more') }}</a>
    {% endif %}
  </nav>{% endif %}''' + html[end:]
