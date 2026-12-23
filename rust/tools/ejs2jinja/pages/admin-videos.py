MAP = {
    '#a66d255d73a3': "{% with pageData = {'copy': t('admin.media_copy'), 'delC': t('admin.videos_del_confirm')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
    '= items.length ': "{{ items|length }}",
    # Hoeveel ruimte de eigen video's innemen (shaer-3y5a.1).
    '#4477df3a97e1': "{% if usedBytes is truthy %}{% set _gb = 1024 ** 3 %}",
    '#ec84fe4f2e56': "{{ (((usedBytes / 1024 ** 2)|ceil) ~ ' MB') if usedBytes < _gb else ((usedBytes / _gb)|toFixed(1) ~ ' GB') }}",
    '#8602390a4f1f': "{{ (maxBytes / _gb)|toFixed(1) }}",
    '#226dc94a7401': "{% endif %}",
    '#305c524df206': "{{ t('admin.videos_failed' if it.status == 'failed' else 'admin.videos_busy') }}",
    '#bc4d5e10432e': "{{ it.name|js_or(it.file) }}",
}
