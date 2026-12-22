# load-more.ejs: de knop "meer laden".
RENAME = {'_oob': 'lm_oob', '_target': 'lm_target', '_path': 'lm_path', '_base': 'lm_base'}
MAP = {
    '#b55d0e99a758': (
        "{% set lm_oob = oob is defined and (oob is truthy) %}"
        "{% set lm_target = moreTarget if moreTarget is defined and (moreTarget is truthy) else '#feed' %}"
        "{% set lm_path = morePath if morePath is defined and (morePath is truthy) else '' %}"
        "{% set lm_base = moreBase if moreBase is defined and (moreBase is truthy) else '' %}"
    ),
}


# Rust: op het dashboard laadt Berichten 24 gesprekken per keer (zie
# DASHBOARD_PAGE in social-web/src/routes/messages.rs). Daar haalt de knop de
# volgende vanzelf op zodra hij in beeld komt; elders blijft het een knop.
CLICK = 'hx-target="{{ lm_target }}" hx-swap="beforeend">'


def TRANSFORM(html):
    assert html.count(CLICK) == 1, 'load-more: knop niet gevonden'
    return html.replace(
        CLICK,
        'hx-target="{{ lm_target }}" hx-swap="beforeend"'
        '{% if lm_path == \'/messages\' and (dashboard is defined and (dashboard is truthy)) %} hx-trigger="click, intersect once"{% endif %}>',
        1,
    )
