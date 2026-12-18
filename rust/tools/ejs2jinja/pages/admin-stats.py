MAP = {
    '#df52ea591e27': "{{ t('astat.ip_count') if (ipExcluded is truthy) else t('astat.ip_exclude') }}",
    '#7a7d3fbc3e44': "{% set s = stats %}{% set _max = ([1] + (s.series|map(attribute='pageviews')|list))|max %}",
    '#c65caa1371a8': "{% for n in [7, 14, 30, 90] %}",
    '#2062e545fca9': "{{ 'is-on' if s.days == n else '' }}",
    '#4e46a0207bd6': "{% endfor %}",
    '#822fcccae224': "{% set _step = 1 if s.days <= 14 else (4 if s.days <= 31 else 10) %}{% for d in s.series %}{% set i = loop.index0 %}{% set pvPct = (d.pageviews / _max * 100)|round %}{% set visPct = (d.visitors / _max * 100)|round %}",
    '#a8c033d702f8': "{{ d.day|slice_from(8) if (i % _step) == 0 else '\u00a0' }}",
    '#29a3cacc9827': "{% if not s.topPosts|length or s.topPosts[0].views == 0 %}",
    '#cd23da2cace3': "{% if not s.topTracks|length or s.topTracks[0].plays == 0 %}",
    '#4b2e67a0791b': "{{ l.url|strip_proto|slice16(48) }}",
}
