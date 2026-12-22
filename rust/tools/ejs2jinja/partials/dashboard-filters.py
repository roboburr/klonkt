MAP = {
    '#146a2ea5ffd1': "{% for row in [['latest', 'today', 'yesterday'], ['likes', 'video', 'audio', 'post']] %}",
    '#9e3db88691f8': "{% for key in row %}{% set url = feedUrl({'filter': key}) %}",
    '#3b1be2fd8c3b': "{% if filter == key %}",
    '#9dfced257e63': "{{ t('tl.dashboard_' ~ key) }}",
    '#bf395dba41b5': "",
    '#5a5dd60449e5': "{% if filter != 'latest' %}",
    '#fecea5e184a4': "{% if (q is truthy) or (actor is truthy) or filter != 'latest' %}{% set reset = feedUrl({'q': '', 'actor': '', 'filter': 'latest'}) %}",
    '#2f707f387472': "{% if (actor is truthy) and not (selectedActor is defined and (selectedActor is truthy)) %}",
}



# Een nieuw filter wint van een nog lopende laadactie.
def TRANSFORM(html):
    return html.replace('hx-target="#reader-feed" hx-swap="outerHTML">', 'hx-target="#reader-feed" hx-swap="outerHTML" hx-sync="#reader-feed:replace">')
