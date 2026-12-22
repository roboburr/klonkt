import re

# topnav.ejs. `permissions.canCreatePost(user, site)` rekent render.rs vooraf
# uit, als `permissions_canCreatePost`.
RENAME = {
    '_siteUrlBase': 'topnav_siteUrlBase', '_papManagement': 'topnav_pap', '_isAdmin': 'topnav_isAdmin',
    '_isSpecial': 'topnav_isSpecial', '_dashboard': 'topnav_dashboard', '_fedi': 'topnav_fedi',
    '_fediUrl': 'topnav_fediUrl', '_hubUrl': 'topnav_hubUrl', '_isHubPage': 'topnav_isHubPage',
    '_isFediPage': 'topnav_isFediPage', '_isDashboard': 'topnav_isDashboard', '_hasSearch': 'topnav_hasSearch',
    '_canPost': 'topnav_canPost', '_showHeaderFollow': 'topnav_showHeaderFollow',
    '_curLang': 'topnav_curLang', '_langR': 'topnav_langR',
}
MAP = {
    '#5d3eba889875': (
        "{% set topnav_siteUrlBase = siteUrlBase|js_or('') %}"
        "{% set topnav_pap = papChrome is truthy or papManagement is truthy %}"
        "{% set topnav_isAdmin = bodyClass is defined and 'on-admin' in bodyClass %}"
        "{% set topnav_isSpecial = bodyClass is defined and 'on-special' in bodyClass %}"
        "{% set topnav_dashboard = dashboard is truthy %}"
        "{% set topnav_fedi = user is truthy and canManageFedi is truthy and apEnabled is truthy %}"
        "{% set topnav_fediUrl = topnav_siteUrlBase ~ '/news/preview' %}"
        "{% set topnav_hubUrl = topnav_siteUrlBase ~ '/hub' %}"
        "{% set topnav_isHubPage = bodyClass is defined and 'on-klonkt-hub' in bodyClass %}"
        "{% set topnav_isFediPage = bodyClass is defined and 'on-fedi-desktop' in bodyClass and not topnav_isHubPage %}"
        "{% set topnav_isDashboard = topnav_dashboard or topnav_isHubPage or topnav_isFediPage %}"
        "{% set topnav_hasSearch = not topnav_pap and not topnav_isDashboard"
        " and (not (site is truthy) or site.show_search is undefined or site.show_search is truthy)"
        " and not (wardProfile is defined and wardProfile is truthy) %}"
        "{% set topnav_canPost = not topnav_pap and user is truthy and (canMutate is undefined or canMutate is truthy)"
        " and permissions_canCreatePost is truthy %}"
        "{% set topnav_showHeaderFollow = not topnav_pap and not topnav_isAdmin and not topnav_isSpecial"
        " and site is truthy and site.slug is truthy and (apEnabled is undefined or apEnabled is truthy) %}"
    ),
    '#9dbe60a5920d': (
        "{% if langs is defined and langs is truthy and langs|length > 1 %}"
        "{% set topnav_curLang = (langs|selectattr('active')|first or {'code': 'nl'}).code %}"
        "{% set topnav_langR = currentPath|js_or('/') %}"
    ),
    # Alleen in de tak voor admin en moderator: daar is capitalize gelijk.
    '#fd94e557833d': '{{ user.role|capitalize }}',
}


# De opmaak staat in Rust één keer in assets/css/rust-design.css in plaats van
# bij elke paginawissel inline. parity.mjs haalt hetzelfde blok uit de Node-uitvoer.
STYLE_BLOCK = re.compile(r'\n<style>\n/\* =+\n   TOP-NAV — responsive[\s\S]*?</style>\n?')


def TRANSFORM(html):
    html, n = STYLE_BLOCK.subn('', html, count=1)
    assert n == 1, 'topnav: stijlblok niet gevonden'
    return html
