# paid-gate.ejs: een betaalde post voor wie hem niet ontgrendelde.
RENAME = {'_hasPatron': 'pg_hasPatron'}
NAV = ("{% with newerPost = (newerPost if newerPost is defined else none), olderPost = (olderPost if olderPost is defined else none) %}"
       "{% include \"partials/post-nav.html\" %}{% endwith %}")
MAP = {
    '#75dcedfd9e56': NAV,
    " var _hasPatron = (typeof pgPatronUrl !== 'undefined' && pgPatronUrl); ":
        "{% set pg_hasPatron = pgPatronUrl if pgPatronUrl is defined else false %}",
    "= t('pgate.sub_cents', { eur: (pgCents/100).toFixed(2) }) ": "{{ t('pgate.sub_cents', {'eur': (pgCents / 100)|toFixed(2)}) }}",
    '#a13e70220e4a': ("{% with pageData = {'base': siteUrlBase|js_or(''), 'slug': pgSlug, 'hasPatron': pg_hasPatron is truthy,"
                      " 'i18n': {'join': t('pgate.join_short'), 'confirm': t('pgate.confirm'), 'failed': t('pgate.failed'), 'error': t('pgate.error')}} %}"
                      "{% include \"partials/page-data.html\" %}{% endwith %}"),
}
