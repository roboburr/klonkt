RENAME = {
    '_siteUrlBase': 'btab_siteUrlBase', '_path': 'btab_path', '_canPost': 'btab_canPost',
    '_ownProfile': 'btab_ownProfile', '_homeHref': 'btab_homeHref', '_p': 'btab_p', '_active': 'btab_active',
    '_fediTabHref': 'btab_fediTabHref',
}
MAP = {
    '#db764ef291d8': (
        "{% set btab_siteUrlBase = siteUrlBase|js_or('') %}"
        "{% set btab_path = currentPath|js_or('/') %}"
        "{% set btab_canPost = user is truthy and (canMutate is undefined or canMutate is truthy) and permissions_canCreatePost is truthy %}"
        "{% set btab_ownProfile = ('/users/' ~ user.username) if user is truthy else none %}"
        "{% set btab_homeHref = btab_siteUrlBase ~ '/' %}"
        "{% set btab_p = (btab_path[btab_siteUrlBase|length:] or '/') if (btab_siteUrlBase and startsWith(btab_path, btab_siteUrlBase)) else btab_path %}"
        "{% set btab_active = 'home' if (btab_p == '/' or btab_p == '') else"
        " ('search' if (startsWith(btab_p, '/search') or startsWith(btab_p, '/tag/') or startsWith(btab_p, '/type/')) else"
        " ('create' if (btab_p == '/posts/new' or test('^/posts/[^/]+/edit$', btab_p)) else"
        " ('connect' if (dashboard is truthy or startsWith(btab_p, '/news/preview') or startsWith(btab_p, '/hub')"
        " or startsWith(btab_p, '/connect') or startsWith(btab_p, '/messages') or startsWith(btab_p, '/blocking')) else"
        " ('profile' if (startsWith(btab_p, '/account') or startsWith(btab_p, '/boosts')"
        " or (btab_ownProfile and startsWith(btab_p, btab_ownProfile))) else"
        " ('login' if startsWith(btab_p, '/auth/login') else none))))) %}"
    ),
    '#086f11c3bde3': "{% if user is truthy and canManageFedi is truthy and apEnabled is truthy %}{% set btab_fediTabHref = btab_siteUrlBase ~ '/news/preview' %}",
}
