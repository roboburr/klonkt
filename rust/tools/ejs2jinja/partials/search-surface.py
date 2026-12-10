RENAME = {'_page': 'search_page', '_base': 'search_base', '_q': 'search_q'}
MAP = {
    '#dcb13a000f26': (
        "{% set search_page = mode == 'page' %}"
        "{% set search_base = siteUrlBase|js_or('') %}"
        "{% set search_q = (query|js_or('')) if search_page else '' %}"
    ),
    '#87f070b55255': "{{ {'looking': t('search.fedi_looking')}|stringify }}",
}
