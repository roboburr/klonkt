MAP = {
    '#776923127ea3': "{% set profile = connectDisplay(person) %}{% set handle = profile.handle %}{% set domainAt = lastIndexOf(handle, '@') %}{% set url = feedUrl({'actor': person.actor_uri, 'filter': 'latest', 'q': ''}) %}{% set direction = '↔' if person.direction == 'mutual' else ('→' if person.direction == 'following' else '←') %}",
    '#23500b4cef79': "{{ sliceBefore(handle, domainAt) }}",
    '#28b88f3e4d3e': "{{ sliceFrom(handle, domainAt) }}",
    '#d204fa8d57b1': "{{ t('tl.dir_' ~ person.direction) }}",
    '#4428f7041d50': "{% with person = person %}{% include \"partials/connect-account-actions.html\" %}{% endwith %}",
    '#847d831dc2a0': "{% if actor == person.actor_uri %}",
}
