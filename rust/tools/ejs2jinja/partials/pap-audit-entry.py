MAP = {
    '#9e8812ff3824': "{% set who = entry.actor_name|js_or(entry.actor_id) %}{% set kind = 'moderation' if startsWith(entry.action, 'moderation.') else 'account' %}",
    '#fe1de866c366': "{{ who|String|charAt(0)|toUpperCase }}",
    '#106f8cfb1a5c': "{{ auditActionLabels[entry.action]|js_or(entry.action) }}",
    '#1fb4614b03a1': "{% if startsWith(entry.action, 'moderation.post.') %}",
}
