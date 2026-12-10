# read-article.ejs: één bericht in de leesstroom.
RENAME = {'_b': 'ra_b', '_newer': 'ra_newer', '_older': 'ra_older', '_titel': 'ra_titel'}
MAP = {
    '#a2321dd5326b': (
        "{% set ra_b = siteUrlBase|js_or('') %}"
        "{% set ra_newer = newerPost if newerPost is defined and (newerPost is truthy) else none %}"
        "{% set ra_older = olderPost if olderPost is defined and (olderPost is truthy) else none %}"
        "{% set ra_titel = post.title|js_or(('🔒 ' ~ t('fgate.title')) if post.locked is truthy else '') %}"
    ),
}
