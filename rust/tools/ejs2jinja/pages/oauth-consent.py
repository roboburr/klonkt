MAP = {
    '#c5ad1f2efd65': '{{ sites[0].slug }}',
    '#5ac6c74bd1f7': '{{ sites[0].title|js_or(sites[0].slug) }}',
    '#e54a8fe4e882': '{{ s.title|js_or(s.slug) }}',
    '#aebc3f8fe006': "{% for k in (scopeLines if scopeLines is defined else ['oauth.scope_read', 'oauth.scope_write']) %}",
    '#029723573bda': '{{ t(k) }}',
    '#4e46a0207bd6': '{% endfor %}',
}
