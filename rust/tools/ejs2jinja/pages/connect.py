MAP = {
    '#685377455b6a': "{% with success = success, error = error %}{% include \"partials/connect-controls.html\" %}{% endwith %}",
    '#9de293ef6276': "{% set conns = connections if (connections is truthy) else [] %}{% set reachable = conns|rejectattr('unreachable')|list %}{% set unreachable = conns|selectattr('unreachable')|list %}",
    '#c9e9f1f3aa70': "{% for c in reachable %}{% set v = connectDisplay(c) %}",
    '#66957033abb1': "{% for c in unreachable %}{% set v = connectDisplay(c) %}",
    '#8513cdc1bce8': "{{ '↔' if c.direction == 'mutual' else ('→' if c.direction == 'following' else '←') }}",
    '#611b2edaaae0': "{{ t('tl.dir_' ~ c.direction) }}",
    '#ed3df62d0e3b': "{{ unreachable|length }}",
}
