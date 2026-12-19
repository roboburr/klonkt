MAP = {
    '#04fcc06e4f4c': "{% set _compact = (compact is defined and (compact is truthy)) %}{% set _initial = (actor.actor_name|js_or(actor.actor_handle)|js_or('?')|replace('@', '')|slice16(1)|toUpperCase) %}",
    '#1ed5339c30a2': "{{ actor.actor_url|js_or(actor.actor_uri) }}",
    '#fa97b978a2c4': "{{ actor.actor_name|js_or(actor.actor_handle) }}",
    '#b76bda78fb0a': "{{ t('fedi.remote_as', {'site': (siteTitle if siteTitle is defined else '')}) }}",
}
