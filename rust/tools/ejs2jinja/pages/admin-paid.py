MAP = {
    '#d315eb220a7d': "{{ t('apaid.unchanged') if (status.hasSecret is truthy) else '' }}",
    '#b95adaa499e0': "{{ (status.defaultMinCents / 100)|toFixed(2) if (status.defaultMinCents is truthy) else '' }}",
    '#676b490dd858': "{{ t('apaid.fail_' ~ fail) }}",
    '#88bd1ed9e411': "{{ t('apaid.reconnect' if (status.connected is truthy) else 'apaid.connect') }}",
}
