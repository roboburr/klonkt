MAP = {
    '#85b6832ab09e': "{% set c = nlCounts if nlCounts is defined else {'confirmed': 0, 'pending': 0, 'unsub': 0} %}{% set msg = nlMsg if nlMsg is defined else '' %}{% set msgKind = nlMsgKind if nlMsgKind is defined else '' %}{% set hist = nlHistory if nlHistory is defined else [] %}{% set smtp = nlSmtp if nlSmtp is defined else false %}",
    '#373247ea12c7': "{% set _sendConfirm = t('anews.send_confirm', {'n': c.confirmed}) %}",
    '#07dcf409aadc': "{% set _recipients = t('anews.recipients') %}",
    '#5f596f336a9d': "{{ formatDateTime(h.sent_at) if (formatDateTime is defined) else h.sent_at }}",
}
