RENAME = {'_base': 'csheet_base', '_fediHref': 'csheet_fediHref', '_hubHref': 'csheet_hubHref'}
MAP = {
    '#cf1aeee14818': (
        "{% if user is truthy and canManageFedi is truthy and apEnabled is truthy %}"
        "{% set csheet_base = siteUrlBase|js_or('') %}"
        "{% set csheet_fediHref = csheet_base ~ '/news/preview' %}"
        "{% set csheet_hubHref = csheet_base ~ '/hub' %}"
    ),
}
SUFFIX = '{% endif %}'
