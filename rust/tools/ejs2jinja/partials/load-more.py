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

