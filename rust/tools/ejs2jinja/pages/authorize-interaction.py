MAP = {
    '#31f88186c5f9': "{% with target = target, uri = uri, siteTitle = siteTitle, replyOnly = true, replyOpen = true %}{% include \"partials/remote-object.html\" %}{% endwith %}",
    '#1202b9c2772e': "{% with action = '/fediverse/' ~ m.id ~ '/edit', placeholder = t('fedi.reply_ph'), submitLabel = t('fedi.save_edit'), rows = 3, initialHtml = m.content, initialText = m.editable, defaultLang = m.language, noAttach = true, participants = m.mentions %}{% include \"partials/reply-editor.html\" %}{% endwith %}",
    '#3fa877e3248c': "{% with target = target, uri = uri, reacted = (reacted if reacted is defined else {'liked': false, 'boosted': false}), siteTitle = siteTitle, replyOpen = (replyOpen is defined and (replyOpen is truthy)), reportOpen = (reportOpen is defined and (reportOpen is truthy)) %}{% include \"partials/remote-object.html\" %}{% endwith %}",
    " if (m.created_at && typeof formatDateTime === 'function') { ": "{% if (m.created_at is truthy) and (formatDateTime is defined) %}",
}
