MAP = {
    '#d8a26ebd8bab': "{% set _tseen = seen if (seen is defined and (seen is truthy)) else 0 %}{% set _tnew = n.threadNew if (n.threadNew is defined) else false %}{% set _tpeople = n.people if (n.people is truthy) else [] %}{% set _peer = n.contact if (n.contact is truthy) else (_tpeople[0] if _tpeople|length else {}) %}{% set _thandle = n.threadHandle|js_or('') %}{% set _tlabel = n.threadLabel|js_or(_peer.name)|js_or(_thandle)|js_or(n.post.title if n.post else '')|js_or(t('msg.you')) %}{% set _tid = 'msg-thread-' ~ (n.key|encodeURIComponent) %}{% set _open = (openThread is defined and openThread == n.key) %}{% set _twave = n.threadHasWave if (n.threadHasWave is defined) else false %}",
    '#aa50527f7e5e': "{{ _tlabel|replace('@', '')|slice16(1)|toUpperCase }}",
    '#80215a65b074': "{% set _rt = n.replyTo if (n.replyTo is truthy) else {} %}{% set _thread = (_rt.interactionId is truthy) and (_rt.postSlug is truthy) %}",
    '#a14e91a28937': "{% set _kan = (canMutate is truthy) and (((_thread is truthy) and (mayReply is undefined or mayReply != false)) or (not (_thread is truthy) and (_rt.actorUri is truthy))) %}",
    '#16bfb176fbd5': "{% set _dashboardReply = (dashboard is defined and (dashboard is truthy)) and (canMutate is truthy) and not (movedTo is defined and (movedTo is truthy)) %}",
    '#7e256ecf699f': "{% set _base = siteUrlBase|js_or('') %}",
    '#1f104fb7c289': "{% for m in (n.messages if (n.messages is truthy) else []) %}",
    '#c1e6c1c5f528': "{% with n = m, seen = _tseen, inThread = true, peerIcon = (_peer.icon if _tpeople|length <= 1 else none) %}{% include \"partials/msg-item.html\" %}{% endwith %}",
    '#fb6642d99e39': "{% with action = (siteUrlBase|js_or('')) ~ '/messages/reply' ~ ('?dashboard=1' if (dashboard is defined and (dashboard is truthy)) else ''), hiddenFields = [{'name': 'interaction_id', 'value': _rt.interactionId|js_or('')}, {'name': 'post_slug', 'value': _rt.postSlug|js_or('')}, {'name': 'to', 'value': _rt.actorUri|js_or('')}, {'name': 'message_type', 'value': (_rt.messageType if (_rt.messageId is truthy) else '')}, {'name': 'message_id', 'value': _rt.messageId|js_or('')}], placeholder = t('fedi.reply_ph'), submitLabel = t('fedi.reply'), rows = 2 %}{% include \"partials/reply-editor.html\" %}{% endwith %}",
    '#e49464cff19e': "{{ siteUrlBase|js_or('') }}",
    '#d54e5496f306': "{% set _seen = seen if (seen is defined and (seen is truthy)) else 0 %}{% set _t = 'boost' if n.type == 'announce' else n.type %}{% set _new = (_t != 'sent') and (not (n.readInThread is truthy)) and (tsMs(n.created_at) > _seen) %}{% set _who = n.name|js_or(n.handle)|js_or('') %}{% set _priv0 = (n.visibility == 'followers' or n.visibility == 'direct') %}{% set _kind = 'act' if (_t == 'like' or _t == 'boost' or _t == 'follow' or _t == 'poll_done') else ('mod' if _t == 'report' else 'conv') %}{% set _sub = (inThread is defined and (inThread is truthy)) %}{% set _replyId = n.interactionId if _t == 'reply' else (n.objectUri if _t == 'mention' else (n.outboxId if _t == 'sent' else none)) %}{% set _postReply = (_t == 'reply' or _t == 'sent') and not (_priv0 is truthy) and n.visibility != 'onbekend' %}{% set _mayAddress = (dashboard is defined and (dashboard is truthy)) and (_sub is truthy) and (canMutate is truthy) and not (movedTo is defined and (movedTo is truthy)) and (_replyId is truthy) and (not (_postReply is truthy) or (mayReply is undefined or mayReply != false)) %}{% set _mayEdit = (_t == 'sent') and (n.outboxId is truthy) and (canMutate is truthy) %}{% set _originalUrl = n.note_url if _t == 'mention' else (n.in_reply_to if _t == 'sent' else '') %}{% set _icon = (site.profile_photo if (site is defined and (site is truthy)) else none) if ((_t == 'sent') and (_sub is truthy)) else (n.icon if (n.icon is truthy) else (peerIcon if ((_sub is truthy) and (peerIcon is defined and (peerIcon is truthy))) else none)) %}{% set _initial = ((site.title if (site is defined and (site is truthy) and (site.title is truthy)) else t('msg.you'))) if _t == 'sent' else _who %}{% set _init = (_initial|js_or('?'))|replace('@', '')|slice16(1)|toUpperCase %}{% set _priv = (n.visibility == 'followers' or n.visibility == 'direct') %}",
    '#8d85e28cbe3a': "{% elif _t == 'sent' and not (_sub is truthy) %}",
    '#02956938bc50': "{% elif _t == 'poll_done' %}",
    '#120b37ab6f9e': "{% elif _t == 'boost' %}",
    '#d2508943ebd2': "{% elif _t == 'follow' %}",
    '#d04ba919ceb7': "{% elif _t == 'report' %}",
    '#2d70d34d5cc7': "{% elif _t == 'mention' %}",
    '#ae683be0ca60': "{% elif _t == 'sent' %}",
    '#6635e9c698e3': "{% set _hasWhat = (not (_sub is truthy)) or (_priv is truthy) or ((_t == 'mention') and ((n.help_request is truthy) or (n.wave is truthy))) %}",
    '#a55457b96b30': "{{ t('msg.and_more', {'n': (n.count - 1)}) }}",
    '#49c34d977def': "{{ t('msg.liked_many') if _t == 'like' else t('msg.boosted_many') }}",
    '#2844786e08e1': "{% elif _t == 'like' %}",
    '#1f26b38101fa': "{% elif _t == 'mention' and (n.help_request is truthy) %}",
    '#a3687c13eb17': "{% elif _t == 'mention' and (n.wave is truthy) %}",
    '#f303e1f7ac25': "{% elif (_t == 'reply' or _t == 'mention' or _t == 'sent') and (n.content is truthy) %}",
    '#bc4f2003a6b3': "{% elif _t == 'poll_done' and (n.poll is truthy) %}",
    '#cb78ae56438d': "{% for o in n.poll.options %}",
    '#4a695f012e8f': "{{ (_t ~ ':' ~ _replyId)|encodeURIComponent }}",
    '#60cb6cdb9a3f': "{% if (_mayEdit is truthy) %}{% set base = (siteUrlBase|js_or('')) ~ '/fediverse/' ~ (n.outboxId|encodeURIComponent) %}{% set dashboardQuery = '?dashboard=1' if (dashboard is defined and (dashboard is truthy)) else '' %}{% set pencil = '<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"\\n                     stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">\\n                     <path d=\"m13.5 6.5 4 4M4 20l4.8-1 11-11a2.8 2.8 0 0 0-4-4l-11 11Z\"/>\\n                   </svg>' %}",
    '#63557041d6e2': "{{ base ~ '/edit' ~ dashboardQuery }}",
    '#fa35f15986fb': "{{ n.mentions|stringify }}",
    '#c94981e2189c': "{{ pencil|raw }}",
    '#3021021f05c5': "{% with action = base ~ '/edit' ~ dashboardQuery, placeholder = t('fedi.reply_ph'), submitLabel = t('fedi.save_edit'), rows = 2, initialHtml = n.content, initialText = n.editable, defaultLang = n.language, noAttach = true, participants = n.mentions %}{% include \"partials/reply-editor.html\" %}{% endwith %}",
    '#120ad295f641': "{{ base ~ '/delete' ~ dashboardQuery }}",
    '#6b44105be31f': "{{ (_tlabel ~ ' ' ~ _thandle)|toLowerCase }}",
    '#8247e5a92ae0': "{{ n.post.title|js_or(n.post.slug) }}",
    '#cba32a165018': "{{ _who|String|toLowerCase }}",
    '#2a1cafdc54cc': "{{ formatDateTime(n.published|js_or(n.created_at)) }}",
    '#ac15ad913c65': "{{ emojiName(_who, n.actor_emoji_json) }}",
    '#8349fd4d346e': "",
    '#ac28a54d851f': "{{ n.post_title|js_or(n.post_slug) }}",
    '#39bb5db0e9a9': "{% if (_thandle is truthy) and _thandle != _tlabel %}",
}


def TRANSFORM(html):
    emoji = '''                <button type="button" class="msg-chat-emoji" data-re-emoji title="Emoji" aria-label="Emoji" aria-expanded="false" hidden><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M8 14a4 4 0 0 0 8 0M9 10h.01M15 10h.01"/></svg></button>
'''
    html = html.replace('                <button type="submit" class="msg-chat-send"', emoji + '                <button type="submit" class="msg-chat-send"', 1)
    wave_copy = ''' data-rust-wave-sent="{{ t('guardian.waved') }}" data-rust-wave-failed="{{ t('msg.reply_failed') }}"'''
    html = html.replace('class="msg-wave"', 'class="msg-wave"' + wave_copy).replace('class="msg-quickreply"', 'class="msg-quickreply"' + wave_copy.replace('guardian.waved', 'msg.reply_sent'))
    # Rust: op het dashboard toont een lang gesprek alleen zijn nieuwste
    # berichten (shorten_threads in social-web/src/routes/messages.rs).
    # Bovenaan staat dan "Meer laden", dat de lijst vervangt door het hele
    # gesprek; de tekst van de rest staat verborgen mee, zodat zoeken het
    # gesprek blijft vinden. data-thread-full laat rust-navigation.js bij een
    # verversing vragen om het gesprek heel te laten. Een ingeklapt gesprek
    # komt zonder zijn gelezen berichten; data-thread-folded zegt waar
    # rust-navigation.js de nieuwste haalt zodra het opengaat.
    assert html.count(THREAD_LIST) == 1, 'msg-item: berichtenlijst niet gevonden'
    return html.replace(THREAD_LIST, OLDER, 1)


THREAD_LIST = '<ul class="msg-thread-msgs" id="{{ _tid }}">'
OLDER = (
    '<ul class="msg-thread-msgs" id="{{ _tid }}"{% if (n.threadFull is defined) and (n.threadFull is truthy) %} data-thread-full{% endif %}'
    '{% if (n.threadFolded is defined) and (n.threadFolded is truthy) %}'
    ' data-thread-folded="{{ _base }}/messages?dashboard=1&amp;tail=1&amp;thread={{ n.key|encodeURIComponent }}"{% endif %}>'
    '{% if (n.olderCount is defined) and (n.olderCount is truthy) %}'
    '<li class="msg-thread-older"><button type="button" class="fd-load-more-btn msg-thread-older-btn"'
    ' hx-get="{{ _base }}/messages?dashboard=1&amp;thread={{ n.key|encodeURIComponent }}"'
    ' hx-target="closest .msg-thread-msgs" hx-select=".msg-thread-msgs" hx-swap="outerHTML"'
    ' hx-indicator="this" hx-disabled-elt="this">↑ {{ t(\'feed.load_more\') }}</button>'
    '<span hidden>{{ n.olderText }}</span></li>{% endif %}'
)
