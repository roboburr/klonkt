# linkbio.ejs: de link-in-bio.
RENAME = {'links': 'lb_links', '_photo': 'lb_photo', '_name': 'lb_name', '_bio': 'lb_bio'}
MAP = {
    '#2ced53087b8d': ("{% set lb_links = lbLinks if lbLinks is defined else [] %}"
                      "{% set lb_photo = site.profile_photo if (site is truthy) and (site.profile_photo is truthy)"
                      " else (siteOwnerAvatar if siteOwnerAvatar is defined else '') %}"
                      "{% set lb_name = (site.profile_name|js_or(site.title)|js_or('')) if site is truthy else '' %}"
                      "{% set lb_bio = (site.profile_bio|js_or(site.tagline)|js_or('')) if site is truthy else '' %}"),
    # Geëscaped geschreven, zoals in Node (`<%=`).
    '#334c80f00302': "{{ ('style=\"--lb-brand:' ~ (l.brand|js_string) ~ '\"') if l.brand is truthy else '' }}",
}
