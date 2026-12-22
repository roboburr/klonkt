import re

# profile-header.ejs: de kop met foto, naam, bio en links, en de twee dialogen.
# De hulpjes uit de preamble (_linkHref, _linkVal, het "lid sinds") zijn
# filters in src/view.rs.
RENAME = {
    '_wardPage': 'ph_wardPage', '_showProfile': 'ph_showProfile', '_displayName': 'ph_displayName',
    '_bioText': 'ph_bioText', '_showFollow': 'ph_showFollow', '_profileLinks': 'ph_links', '_base': 'ph_base',
    '_avatarUrl': 'ph_avatarUrl', '_platforms': 'ph_platforms', '_isPrem': 'ph_isPrem', '_sinceStr': 'ph_since',
}
LINKS = "{% for l in ph_links if ph_platforms[l.platform] is truthy %}{% set meta = ph_platforms[l.platform] %}"
MAP = {
    '#486d30311ba9': (
        "{% set ph_wardPage = wardProfile is defined and (wardProfile is truthy) %}"
        "{% set ph_showProfile = (site is truthy) and (ph_wardPage or ((site.profile_enabled is undefined or site.profile_enabled != 0)"
        " and not (bodyClass is defined and 'on-admin' in bodyClass))) %}"
        "{% set ph_displayName = (site.profile_name|js_or(site.title)|js_or('')) if site is truthy else '' %}"
        "{% set ph_bioText = (site.profile_bio|js_or(site.description)|js_or(site.tagline)|js_or('')) if site is truthy else '' %}"
        "{% set ph_showFollow = (site is truthy) and (site.slug is truthy) and (apEnabled is undefined or (apEnabled is truthy)) %}"
        "{% set ph_links = site.profile_links|profile_links if (site is truthy) and (site.profile_links is truthy) else [] %}"
        "{% set ph_base = siteUrlBase|js_or('') %}"
        "{% set ph_avatarUrl = site.profile_photo|js_or(siteOwnerAvatar|js_or('')) if site is truthy else siteOwnerAvatar|js_or('') %}"
        "{% set ph_platforms = platforms_catalog|js_or({}) %}"
        "{% set ph_isPrem = isPremium is defined and (isPremium is truthy) %}"
        "{% set ph_since = site.created_at|since_date if (site is truthy) and (site.created_at is truthy) else '' %}"
    ),
    "= (_displayName || '?').charAt(0).toUpperCase() ": "{{ ph_displayName|js_or('?')|charAt(0)|toUpperCase }}",
    " const _platforms = (typeof platforms_catalog !== 'undefined' && platforms_catalog) || {}; ":
        "{% set ph_platforms = platforms_catalog|js_or({}) %}",
    '#0f3d39f1f130': LINKS,
    "= l.platform === 'email' && l.url.indexOf('mailto:') !== 0 ? ('mailto:' + l.url) : l.url ":
        "{{ ('mailto:' ~ (l.url|js_string)) if l.platform == 'email' and not startsWith(l.url, 'mailto:') else l.url }}",
    "= _isPrem ? '★ Premium' : t('profile.free') ": "{{ '★ Premium' if ph_isPrem is truthy else t('profile.free') }}",
    '#829128d9e820': LINKS + "{% set href = l.url|link_href(l.platform) %}{% set ext = l.platform != 'email' and l.platform != 'phone' %}",
    '= _linkVal(l.url) ': '{{ l.url|link_val }}',
    ' } /* !_wardPage */ ': '{% endif %}',
    ' } /* _showProfile */ ': '{% endif %}',
}


# De opmaak staat in Rust één keer in assets/css/rust-design.css in plaats van
# bij elke paginawissel inline. parity.mjs haalt hetzelfde blok uit de Node-uitvoer.
STYLE_BLOCK = re.compile(r'\n<style>\n/\* Profile header \(v9 collapse pattern\) \*/[\s\S]*?</style>\n?')


def TRANSFORM(html):
    html, n = STYLE_BLOCK.subn('', html, count=1)
    assert n == 1, 'profile-header: stijlblok niet gevonden'
    return html
