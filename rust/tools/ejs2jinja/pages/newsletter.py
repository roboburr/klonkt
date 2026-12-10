# newsletter.ejs: het formulier van de nieuwsbrief en zijn standen.
RENAME = {'_site': 'nl_site', '_title': 'nl_title', 'st': 'nl_st'}
MAP = {
    '#d7ee3f602387': ("{% set nl_site = site|js_or({}) %}"
                      "{% set nl_title = nl_site.title|js_or(t('news.this_artist')) %}"
                      "{% set nl_st = nlState if nlState is defined else 'form' %}"),
    "= (typeof nlEmail!=='undefined')?nlEmail:t('news.your_address') ": "{{ nlEmail if nlEmail is defined else t('news.your_address') }}",
}
