MAP = {
    '#27bfbc44ff7b': "{% set inDashboard = (dashboard is defined and (dashboard is truthy)) %}",
    '#96be4c8cb689': "{{ feedUrl({'offset': offset}) if feedUrl is defined else '' }}",
    '#d1908f5c60ea': "{% if (inDashboard is truthy) and (selectedActor is defined and (selectedActor is truthy)) %}{% set account = selectedActor %}",
    '#c98dd8f4663c': "{{ account.name|replace('@', '')|slice16(1)|toUpperCase }}",
    '#a002c7632758': "{{ t('msg.no_match') if ((inDashboard is truthy) and ((q is truthy) or (actor is truthy) or filter != 'latest')) else t('tl.empty') }}",
    '#e134232d9027': "{% if (offset is truthy) %}{% set prev = feedUrl({'offset': (offset - pageSize) if offset > pageSize else 0}) if feedUrl is defined else '' %}",
    '#b6e50dfcdebd': "{% if (hasMore is truthy) %}{% set next = feedUrl({'offset': offset + pageSize}) if feedUrl is defined else '' %}",
    '#29d5798958f0': "{% with pageData = {'readMore': t('tl.read_more'), 'showLess': t('tl.show_less')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
    ' if (account.handle && account.handle !== account.name) { ': "{% if (account.handle is truthy) and account.handle != account.name %}",
}

