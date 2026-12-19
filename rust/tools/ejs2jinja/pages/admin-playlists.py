MAP = {
    '#846545a65b17': "{% set _csrf = csrfToken if (csrfToken is defined and (csrfToken is truthy)) else '' %}",
    '#da79a025ff6e': "{% set _aplPlaylist = t('apl.pill_playlist') %}{% set _aplAlbum = t('apl.pill_album') %}{% set _aplMixtape = t('apl.pill_mixtape') %}{% set _aplTeken = {'album': '💿', 'playlist': '📃', 'mixtape': '📼'} %}{% set _aplWoord = {'album': _aplAlbum, 'playlist': _aplPlaylist, 'mixtape': _aplMixtape} %}{% set _aplTrack = t('apl.track') %}{% set _aplTracks = t('apl.tracks') %}{% set _aplCopy = t('apl.copy_click') %}{% set _aplEdit = t('apl.edit') %}{% set _aplDelete = t('apl.delete') %}",
    '#e6dd7b2d4796': "{% if (p.cover is truthy) %}style=\"background-image:url('{{ p.cover }}'); background-size:cover; background-position:center\"{% endif %}",
    '#256e1a577a85': "{{ _aplTeken[p.kind]|js_or(_aplTeken.album) }}",
    '#70536f9c439a': "{{ (_aplTeken[p.kind]|js_or(_aplTeken.album)) ~ ' ' ~ (_aplWoord[p.kind]|js_or(_aplAlbum)) }}",
    '#f88cbdf716b8': "{% with pageData = {'csrf': _csrf, 'copied': t('apl.copied'), 'delConfirm': t('apl.delete_confirm'), 'delFailed': t('apl.delete_failed')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
}
