# home.ejs: de voorpagina, als tijdlijn, leesstroom en grid.
RENAME = {'allPosts': 'home_allPosts', '_base': 'home_base'}
MAP = {
    '#7d0065bddcec': "{% set home_allPosts = pinnedPosts + posts %}{% set home_base = siteUrlBase|js_or('') %}",
    '= movedToLabel || movedTo ': '{{ movedToLabel|js_or(movedTo) }}',
    ' if (user && canMutate && permissions.canCreatePost(user, site)) { ':
        '{% if (user is truthy) and (canMutate is truthy) and (permissions_canCreatePost is truthy) %}',
}
