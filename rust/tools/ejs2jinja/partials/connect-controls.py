MAP = {
    '#e9dbf8a6605b': "{% for g in myGuardians %}{% set _st = 'away' if g.availability == 'away' else ('dormant' if g.availability == 'dormant' else 'active') %}{% set _lbl = t('msg.g_away', {'date': (formatDate(g.awayUntil) if (g.awayUntil is truthy) else '?')}) if _st == 'away' else (t('msg.g_offline') if _st == 'dormant' else t('msg.g_available')) %}",
    '#b9eeaf1580ca': "{% set _moved = movedTo if (movedTo is defined and (movedTo is truthy)) else none %}",
    '#ed4262a83dd8': "{{ (connectPrefix|js_or('')) ~ '/news/follow' ~ (connectSuffix|js_or('')) }}",
    '#4e0439b30266': "{% for f in followRequests %}{% set disp = f.follower_name|js_or(f.follower_handle)|js_or(f.follower_uri) %}",
    '#176bf556ba74': "{{ (disp|js_or('?'))|replace('@', '')|slice16(1)|toUpperCase }}",
    '#b14b776b61e7': "{{ (connectPrefix|js_or('')) ~ '/follow-requests/approve' ~ (connectSuffix|js_or('')) }}",
    '#b5ce778b934b': "{{ (connectPrefix|js_or('')) ~ '/follow-requests/deny' ~ (connectSuffix|js_or('')) }}",
    '#ac1b3d5c974f': "{% for request in sentFollowRequests %}{% set v = connectDisplay(request) %}",
    '#e9bc2b8783b3': "{{ (connectPrefix|js_or('')) ~ '/sent-follow-requests/retract' ~ (connectSuffix|js_or('')) }}",
    '#b195ed2f8972': "{{ followRequests|length }}",
    '#4ef0c06d342c': "{{ sentFollowRequests|length }}",
    '#c8f9ccf142e8': "{% if v.display != v.handle %}",
}
