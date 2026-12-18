RENAME = {'_sites': 'owa_sites'}
MAP = {
    '#fb93605fb749': "{% set owa_sites = owaSites if (owaSites is defined and owaSites is truthy) else [] %}",
    '#730983b3696f': "{{ owa_sites[0].slug }}",
    '#83b308646d90': "{{ owa_sites[0].title|js_or(owa_sites[0].slug) }}",
    '#5559ae650b39': "{% for s in owa_sites %}",
    "= i === 0 ? ' checked' : '' ": "{{ ' checked' if loop.first else '' }}",
    '#e54a8fe4e882': "{{ s.title|js_or(s.slug) }}",
    '#226dc94a7401': "{% endif %}",
}
