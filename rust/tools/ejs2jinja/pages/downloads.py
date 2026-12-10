# downloads.ejs: de nummers die te downloaden zijn. De lus heet `t` en
# overschaduwt de vertaling; het knoplabel staat daarom vooraf klaar.
RENAME = {'ts': 'dls_ts', '_dlBtn': 'dls_btn'}
NAV = ("{% with newerPost = (newerPost if newerPost is defined else none), olderPost = (olderPost if olderPost is defined else none) %}"
       "{% include \"partials/post-nav.html\" %}{% endwith %}")
MAP = {
    '#0eca9a9b2c89': "{% set dls_ts = dlTracks if dlTracks is defined else [] %}{% set dls_btn = t('downloads.btn') %}",
    '#75dcedfd9e56': NAV,
}
