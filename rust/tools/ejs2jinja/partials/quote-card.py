MAP = {
    '#97090e0137e9': "{% set _qa = q.author|js_or({}) %}{% set _qm = (q.media|media_parts).imgs %}",
    '#17599a1be238': "{{ avatar(_qa.icon, 96) }}",
    '#b14f7316b3ea': "{{ emojiName(_qa.name|js_or(_qa.handle)|js_or(''), _qa.emojis) }}",
    '#3413f6b00a4b': "{{ emojiHtml(q.content, q.emojis) }}",
    '#83577a3c53a8': "{% if _qm|length %}",
    '#edc8f86fe7fa': "{{ _qm[0].url }}",
    '#f6926b837f78': "{{ thumb(_qm[0].url, 640) }}",
}

