MAP = {
    '#47cddc2ee2fe': "{% with pageData = {'options': optionsJson|from_json, 'blob': regBlob, 'i18n': {'unsupported': t('ppk.unsupported'), 'follow': t('ppk.follow'), 'done': t('ppk.done'), 'failed': t('ppk.failed'), 'cancelled': t('ppk.cancelled'), 'error': t('pgate.error')}, 'postUrl': ((siteUrlBase if (siteUrlBase is defined and (siteUrlBase is truthy)) else '') ~ '/' ~ postSlug)} %}{% include \"partials/page-data.html\" %}{% endwith %}",
}
