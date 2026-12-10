RENAME = {
    'label': 'bell_label', 'bellBase': 'bell_base', 'bellItems': 'bell_items', 'messagesHref': 'bell_messagesHref',
    'who': 'bell_who', 'verb': 'bell_verb', 'href': 'bell_href',
}
MAP = {
    '#043e2de8dc79': (
        "{% set bell_label = t('nav.dm_new' if directMessageUnread is truthy else 'nav.dm_clear') %}"
        "{% set bell_base = siteUrlBase|js_or('') %}"
        "{% set bell_items = bellNotifications if bellNotifications is sequence else [] %}"
        "{% set bell_messagesHref = bell_base ~ '/news/preview?panel=messages' %}"
    ),
    '#34b50aa562d1': (
        "{% for item in bell_items %}"
        "{% set bell_who = item.actor|js_or(t('notif.someone')) %}"
        "{% set bell_verb = t('nav.bell_dm') if item.isDirect is truthy"
        " else (t('notif.followed') if item.type == 'follow'"
        " else (t('notif.liked') if item.type == 'like'"
        " else (t('notif.boosted') if item.type == 'boost'"
        " else (t('notif.replied') if item.type == 'reply'"
        " else (t('notif.mentioned') if item.type == 'mention'"
        " else (t('notif.reported') if item.type == 'report'"
        " else (t('nav.bell_poll') if item.type == 'poll_done' else ''))))))) %}"
        "{% set bell_href = (bell_base ~ '/news/preview?panel=messages&openThread=' ~ (item.threadKey|encodeURIComponent))"
        " if item.threadKey is truthy else bell_messagesHref %}"
    ),
}
