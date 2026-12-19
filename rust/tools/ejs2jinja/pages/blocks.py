MAP = {
    '#9b3318c3cc5e': "{% set connectUrl = (siteUrlBase if (siteUrlBase is defined and (siteUrlBase is truthy)) else '') ~ '/news/preview?panel=connect' %}",
    '#26ade8b78181': "{{ b.label|js_or(b.target) }}",
}
