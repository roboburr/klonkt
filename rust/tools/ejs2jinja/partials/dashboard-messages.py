MAP = {
    '#35ec0173d253': "{% with items = inbox.items, hasMore = inbox.hasMore, nextOffset = inbox.nextOffset, seenAt = inbox.seenAt, success = messageSuccess, error = messageError %}{% include \"pages/messages.html\" %}{% endwith %}",
    '#174513a6a251': "{% with action = moreBase ~ '/messages/reply?dashboard=1', hiddenFields = [{'name': 'message_type', 'value': ''}, {'name': 'message_id', 'value': ''}], placeholder = t('fedi.reply_ph'), submitLabel = t('fedi.send'), rows = 4 %}{% include \"partials/reply-editor.html\" %}{% endwith %}",
    '#e3d8304bde97': "{% with action = '', placeholder = t('fedi.reply_ph'), submitLabel = t('fedi.save_edit'), rows = 4, noAttach = true, mentionsSlot = true %}{% include \"partials/reply-editor.html\" %}{% endwith %}",
}


def TRANSFORM(html):
    opening = '  {% if (notifUnread is truthy) %}'
    assets = '''  {% if (canMutate is truthy) and not (movedTo is truthy) %}<link data-rust-emoji-chat rel="stylesheet" href="/assets/css/reply-editor.css?v={{ assetVersion|js_or('1') }}">{% endif %}
'''
    return html.replace(opening, assets + opening, 1)
