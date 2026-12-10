# ward-profile.ejs: het profiel van een ward, het enige wat een bezoeker ziet.
RENAME = {
    '_name': 'wp_name', '_bio': 'wp_bio', '_photo': 'wp_photo', '_catalog': 'wp_catalog', '_links': 'wp_links',
    '_showFollow': 'wp_showFollow',
}
MAP = {
    '#9df2b4282e4a': (
        "{% set wp_name = site.profile_name|js_or(site.title)|js_or(site.slug) %}"
        "{% set wp_bio = site.profile_bio|js_or(site.description)|js_or(site.tagline)|js_or('') %}"
        "{% set wp_photo = site.profile_photo|js_or('') %}"
        "{% set wp_catalog = platforms_catalog|js_or({}) %}"
        "{% set wp_links = wardLinks|js_or([])|known_platforms(wp_catalog) %}"
        "{% set wp_showFollow = (site.slug is truthy) and (apEnabled is undefined or (apEnabled is truthy)) %}"
    ),
    '= String(_name).charAt(0).toUpperCase() ': '{{ wp_name|charAt(0)|toUpperCase }}',
    '#2127bb225528': (
        "{% for l in wp_links %}{% set meta = wp_catalog[l.platform] %}"
        "{% set ext = l.platform != 'email' and l.platform != 'phone' %}"
    ),
    '= _href(l.platform, l.url) ': '{{ l.url|ward_link_href(l.platform) }}',
}
