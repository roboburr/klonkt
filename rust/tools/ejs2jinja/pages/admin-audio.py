MAP = {
    '#4671f55c1e5b': "{% set _aaudUntitled = t('aaud.untitled') %}{% set _aaudPlay = t('aaud.play') %}{% set _aaudEdit = t('aaud.edit') %}{% set _aaudDlOn = t('aaud.dl_on') %}{% set _aaudDlOff = t('aaud.dl_off') %}{% set _aaudDelete = t('aaud.delete') %}{% set _aaudCopy = t('aaud.copy_click') %}{% set _aaudDelConfirm = t('aaud.delete_confirm') %}{% set _aaudFediBtn = t('aaud.fedi_open_btn') %}{% set _aaudFediOn = t('aaud.fedi_open_on') %}{% set _aaudFediConfirm = t('aaud.fedi_open_confirm') %}",
    '= tracks.length ': "{{ tracks|length }}",
    '#732189c6901e': "{{ t.title|js_or(_aaudUntitled) }}",
    '#bab19322276d': "{{ ((t.size / 1024)|round|int ~ ' KB') if (t.size is truthy) else '—' }}",
    '#6621ba426ecf': "{% with csrfToken = (csrfToken if csrfToken is defined else '') %}{% include \"partials/track-editor.html\" %}{% endwith %}",
    '#08bb90840918': "{% with pageData = {'change_failed': t('aaud.change_failed'), 'copied': t('aaud.copied'), 'create_failed': t('aaud.create_failed'), 'dl_off': t('aaud.dl_off'), 'dl_on': t('aaud.dl_on'), 'editor_not_loaded': t('aaud.editor_not_loaded'), 'err_unexpected': t('aaud.err_unexpected'), 'failed': t('aaud.failed'), 'new_track': t('aaud.new_track'), 'no_file': t('aaud.no_file'), 'pause': t('aaud.pause'), 'play': t('aaud.play'), 'st_done': t('aaud.st_done'), 'st_error': t('aaud.st_error'), 'st_queued': t('aaud.st_queued'), 'st_transcoding': t('aaud.st_transcoding'), 'st_uploading': t('aaud.st_uploading'), 'untitled': t('aaud.untitled')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
}
