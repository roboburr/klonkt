MAP = {
    '#cdfad1d87de6': "{{ t('asite.title_new') if (isNew is truthy) else (t('asite.title_edit') ~ ': ' ~ (site.title|js_or(''))) }}",
    '#4fc121beb943': "{{ '/admin/sites/create' if (isNew is truthy) else ('/admin/sites/' ~ site.slug ~ '/save') }}",
    '#dbd67a83d5a6': "{{ avatar(site.profile_photo|js_or(''), 128) }}",
    '#39ab57c38bfa': "{% set _curAccent = (site.accent|js_or('#c2410c'))|toLowerCase %}",
    '#cdb4a453534f': "{{ 'checked' if (a.color|toLowerCase) == _curAccent else '' }}",
    '#68dac715d447': "{% set td = site.theme_override|js_or('') %}",
    '#cb6d92432920': "{% set lc = site.layout|js_or('') %}",
    '#eb489844fedb': "{{ 'checked' if lc == l.id else '' }}",
    '#e072645d6921': "{{ 'checked' if site.palette|js_or('klonkt') == p.key else '' }}",
    '#98dc331bda1b': "{% set _a = site.feed_alt_view if site.feed_alt_view in ['timeline', 'auto'] else 'reader' %}",
    '#449281349013': "{{ t('asite.feed_alt_' ~ _a) }}",
    '#40a2bcb65748': "{{ t('asite.submit_create') if (isNew is truthy) else t('asite.submit_save') }}",
}
