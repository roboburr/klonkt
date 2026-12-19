MAP = {
    '#99eaaf140e53': "{{ l.name|js_or(l.handle)|js_or(l.actor_uri) }}",
    '= luisteraars.length ': "{{ luisteraars|length }}",
    '#2ad630a29753': "{{ formatDate(l.last_delivery_at) if (l.last_delivery_at is truthy) else t('alis.lis_never') }}",
}
