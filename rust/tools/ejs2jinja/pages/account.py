MAP = {
    '#97f7dc9a5aea': "{% set _av = siteAvatar|js_or('') %}",
    '#fe045ac8c358': "{% for l in langs %}{% set sel = (account.lang == l.code) if (account is truthy and account.lang is truthy) else (l.active is truthy) %}",
    '#6b03284d0673': "{{ 'Actor profile' if (papActor is defined and (papActor is truthy)) else t('acct.site') }}",
    '#795300b2b9d2': "{{ ('selected' if l.platform == p.key else '') }}",
    '#0b7e2ca952ec': "{% for l in profileLinks|js_or([]) %}",
    '#36b10a41c180': "{% for request in followRequests %}",
    '#90bb40971c31': "{{ request.follower_handle|js_or(request.follower_uri) }}",
    '#700d4edd3468': "{% for request in sentFollowRequests %}",
    '#726a3493170e': "{{ request.handle|js_or(request.name)|js_or(request.actor_uri) }}",
    '#b9759a029880': "{{ a.client_name|js_or(t('acct.oauth_unknown_app')) }}",
    '#65e013303b3b': "{% for p in (a.scope|js_or('c2s'))|split_ws %}{% if not loop.first %} + {% endif %}{% if p == 'c2s' %}{{ t('oauth.scope_name_c2s') }}{% elif p == 'read' %}{{ t('oauth.scope_name_read') }}{% elif p == 'write' %}{{ t('oauth.scope_name_write') }}{% elif p == 'write:door' %}{{ t('oauth.scope_name_door') }}{% else %}{{ p }}{% endif %}{% endfor %}",
    '#19381007b917': "{{ formatDate(a.last_used_at) if (a.last_used_at is truthy) else t('acct.oauth_never') }}",
}
