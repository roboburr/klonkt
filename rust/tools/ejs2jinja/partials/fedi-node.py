# fedi-node.ejs: één reactie uit de fediverse, met zijn antwoorden eronder.
#
# `locals.__reAssets` was in Node een vlag op de kopie van de locals die elke
# include krijgt: wie hem zet, zet hem voor zijn eigen antwoord-editor en zijn
# kinderen, niet voor zijn broers. Hier: `reAssets` komt binnen, en wat
# verder gaat is `fn_reOut`.
MEDIA = "(n.media is truthy) and (n.media|length is truthy)"
CHILD = ("{% with n = c, canManageSite = (canManageSite if canManageSite is defined else false), _base = _base,"
         " siteAvatar = (siteAvatar if siteAvatar is defined else none), postSlug = (postSlug if postSlug is defined else none),"
         " reAssets = fn_reOut %}{% include \"partials/fedi-node.html\" %}{% endwith %}")
EDITOR = ("{% with action = (_base|js_string) ~ '/posts/' ~ (postSlug|js_string) ~ '/fedi-reply',"
          " hiddenFields = [{'name': 'interaction_id', 'value': n.id}], placeholder = t('fedi.reply_ph'),"
          " submitLabel = t('fedi.send'), rows = 2, participants = n.participants|js_or([]), reAssets = fn_reOut %}"
          "{% include \"partials/reply-editor.html\" %}{% endwith %}")
MAP = {
    "= (n.actor_name || '?').charAt(0).toUpperCase() ": "{{ n.actor_name|js_or('?')|charAt(0)|toUpperCase }}",
    '- emojiName(n.actor_name, n.actor_emoji_json) ': '{{ emojiName(n.actor_name, n.actor_emoji_json) }}',
    '- emojiHtml(n.content, n.emoji_json) ': '{{ emojiHtml(n.content, n.emoji_json) }}',
    ' if (!locals.__reAssets) { locals.__reAssets = 1; ': '{% if not fn_reIn %}',
    " if ((m.mediaType || '').indexOf('image/') === 0) { ": "{% if m.mediaType|js_or('')|js_string is startingwith('image/') %}",
    " } else if ((m.mediaType || '').indexOf('audio/') === 0) { ": "{% elif m.mediaType|js_or('')|js_string is startingwith('audio/') %}",
    "= n.acted_like ? t('fedi.unlike_short') : t('fedi.like_short') ": "{{ t('fedi.unlike_short') if (n.acted_like is truthy) else t('fedi.like_short') }}",
    "= n.acted_boost ? t('tl.unboost') : t('fedi.boost_short') ": "{{ t('tl.unboost') if (n.acted_boost is truthy) else t('fedi.boost_short') }}",
    '#ffc8de2d77c2': EDITOR,
    '#b9f84576079e': CHILD,
}
PREFIX = ("{% set fn_reIn = reAssets is defined and (reAssets is truthy) %}"
          "{% set fn_reOut = fn_reIn or (" + MEDIA + ") %}")
