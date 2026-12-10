# post-body.ejs: het lijf van een bericht in de stroom, of zijn poort.
RENAME = {'_acc': 'pb_acc', '_teaser': 'pb_teaser', '_b': 'pb_b', '_href': 'pb_href', '_html': 'pb_html'}
MAP = {
    '#03b3cac05bdb': (
        "{% set pb_acc = access if access is defined and (access is truthy) else 'full' %}"
        "{% set pb_teaser = teaser if teaser is defined and (teaser is truthy) else '' %}"
        "{% set pb_b = _base if _base is defined and (_base is truthy) else '' %}"
        "{% set pb_href = pb_b ~ '/' ~ (post.slug|js_string) %}"
        "{% set pb_html = content_html if content_html is defined and (content_html is truthy) else '' %}"
    ),
    "= t('pgate.sub_cents', { eur: (post.paid_min_cents/100).toFixed(2) }) ":
        "{{ t('pgate.sub_cents', {'eur': (post.paid_min_cents / 100)|toFixed(2)}) }}",
}
