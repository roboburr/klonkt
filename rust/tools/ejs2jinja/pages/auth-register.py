RENAME = {'_code': 'register_code'}
MAP = {
    '#044babf0e9f9': '{% for L in (langs if langs is defined else []) %}',
    '#5a9583e7193e': "{% set register_code = setupCode if setupCode is string else '' %}",
    '#949b8dc7849e': "{{ ('/auth/register' ~ (('?code=' ~ (register_code|encodeURIComponent)) if register_code else ''))|encodeURIComponent }}",
}
