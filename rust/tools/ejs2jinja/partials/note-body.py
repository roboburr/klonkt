MEDIA_BLOCK = (
    '\n'
    '    <div class="tl-media">\n'
    '      {% for m in _imgs %}\n'
    '        <a class="tl-media-img" href="{{ m.url }}" target="_blank" rel="noopener"><img src="{{ thumb(m.url, 1280) }}" alt="{{ m.name|js_or(\'\') }}" loading="lazy" decoding="async"></a>\n'
    '      {% endfor %}\n'
    '    </div>\n'
)

MAP = {
    '#ec0f73fbafa3': (
        "{% set _mp = nb.media_json|media_parts %}"
        "{% set _imgs = _mp.imgs %}"
        "{% set _vids = _mp.vids %}"
        "{% set _auds = _mp.auds %}"
        "{% set _hasVisual = (_imgs|length > 0) or (_vids|length > 0) or (_auds|length > 0) %}"
        "{% set _nsfwVisual = (nb.nsfw is truthy) and (_hasVisual is truthy) %}"
        "{% set _nsfwText = (nb.nsfw is truthy) and not (_hasVisual is truthy) %}"
        "{% set _wrapImages = (wrapTimelineImages is truthy) and (_imgs|length > 0) and (nb.content is truthy) and not (_nsfwVisual is truthy) %}"
        "{% set _quote = noteCard(nb.quote_json, nb.embed_json, nb.suppressEmbedCard) %}"
        "{% set _noAudio = (nb.suppressAudio is truthy) %}"
        "{% set _noVideo = (nb.suppressVideo is truthy) %}"
        "{% if false %}"
    ),
    '#2842a73314e3': "{% for m in _imgs %}",
    '#bae87130cd14': "{{ thumb(m.url, 1280) }}",
    '#4e46a0207bd6': "{% endfor %}",
    '#1387fe2cb318': (
        "{% set _embedStripUrl = nb.embedStripUrl|js_or(nb.embedUrl)|js_or(_quote.embedUrl if _quote is defined and _quote else none) %}"
        "{% if (_wrapImages is truthy) %}"
    ),
    '#c1c723a3b25e': MEDIA_BLOCK,
    '#d898778952b1': "{% if (_nsfwText is truthy) %}",
    '#de7ca9d4d45f': '{% with cw = nb.cw %}{% include "partials/nsfw-veil.html" %}{% endwith %}',
    '#ea78fb701bbd': "{{ noteContentHtml(nb.content, nb.emoji_json, _embedStripUrl) }}",
    '#74c140a69a7e': "{% if (_wrapImages is truthy) %}",
    '#6b5583e47120': "{% if (_quote is truthy) %}",
    '#74ecbd9e4825': '{% with q = _quote %}{% include "partials/quote-card.html" %}{% endwith %}',
    '#29b97499a28d': "{% if (_nsfwVisual is truthy) %}",
    '#4e01f5f1d9ca': "{% if (_imgs|length > 0) and not (_wrapImages is truthy) %}" + MEDIA_BLOCK + "{% endif %}",
    '#b9df335c3009': "{% if not (_noVideo is truthy) %}{% for m in _vids %}",
    '#c9f087722276': "{% endfor %}{% endif %}",
    '#17cd49eed5d9': "{% if not (_noAudio is truthy) %}{% for m in _auds %}",
}
