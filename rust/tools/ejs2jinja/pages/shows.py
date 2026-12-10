# shows.ejs: de agenda en "hou me op de hoogte".
RENAME = {'ss': 'sh_ss', 'st': 'sh_st'}
MAP = {
    '#31dffabea8e5': ("{% set sh_ss = shows if shows is defined else [] %}"
                      "{% set sh_st = notifyState if notifyState is defined else none %}"),
    "= (s.date||'').slice(8) ": "{{ s.date|js_or('')|slice_from(8) }}",
    "= (s.date||'').slice(5,7) ": "{{ s.date|js_or('')|slice_from(5)|slice16(2) }}",
    "= (s.date||'').slice(0,4) ": "{{ s.date|js_or('')|slice16(4) }}",
}
