MAP = {
    '#67d74e9a8bb1': "{{ s.ua_label|js_or(t('push.device')) }}",
    '#58a55bbfe5bf': "{{ (s.created_at|js_or(''))|slice16(10) }}",
    '#f0166cd3c59a': "{{ {'vapid': vapidKey, 'alerts': defaultAlerts, 'saved': subscriptions|push_saved_map, 'i18n': {'on': t('push.state_on'), 'off': t('push.state_off'), 'denied': t('push.state_denied'), 'unknown': t('push.state_unknown'), 'unsupported': t('push.state_unsupported'), 'failed': t('push.enable_failed')}}|json_script }}",
}
