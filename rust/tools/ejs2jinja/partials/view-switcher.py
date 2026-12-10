# view-switcher.ejs: Solo/Cirkel en Tijdlijn/Lezen/Grid.
RENAME = {
    '_bc': 'vs_bc', '_onShows': 'vs_onShows', '_neutral': 'vs_neutral', '_leesUit': 'vs_leesUit',
    '_gridStandaard': 'vs_gridStandaard', '_alt': 'vs_alt', '_tweede': 'vs_tweede', '_alleenGrid': 'vs_alleenGrid',
    '_icoon': 'vs_icoon', '_sbA': 'vs_sbA', '_onCirkel': 'vs_onCirkel', '_sb': 'vs_sb',
}
# _dood(v): Lezen kan niet in de cirkel.
DOOD = "(v == 'reader' and vs_leesUit)"
MAP = {
    '#2930fc5d8a82': (
        "{% set vs_bc = bodyClass if bodyClass is string else '' %}"
        "{% set vs_onShows = 'on-shows' in vs_bc %}"
        "{% set vs_neutral = 'on-shows' in vs_bc or 'on-downloads' in vs_bc or 'on-post' in vs_bc or 'on-epk' in vs_bc"
        " or 'on-linkbio' in vs_bc or 'on-newsletter' in vs_bc or 'on-archive' in vs_bc %}"
        "{% set vs_leesUit = 'on-cirkel' in vs_bc %}"
        "{% set vs_gridStandaard = site is defined and (site is truthy) and site.feed_view_default == 'grid' %}"
        "{% set vs_alt = site.feed_alt_view|js_or('reader') if site is defined and (site is truthy) else 'reader' %}"
        "{% set vs_alt = vs_alt if vs_alt in ['reader', 'timeline', 'auto'] else 'reader' %}"
        "{% set vs_tweede = ['reader', 'timeline'] if vs_alt == 'auto' else [vs_alt] %}"
        "{% set vs_alleenGrid = vs_leesUit and vs_tweede == ['reader'] %}"
        "{% set vs_icoon = {'reader': '<path d=\"M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z\"/><path d=\"M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z\"/>',"
        " 'timeline': '<line x1=\"8\" y1=\"6\" x2=\"21\" y2=\"6\"/><line x1=\"8\" y1=\"12\" x2=\"21\" y2=\"12\"/><line x1=\"8\" y1=\"18\" x2=\"21\" y2=\"18\"/>"
        "<line x1=\"3\" y1=\"6\" x2=\"3.01\" y2=\"6\"/><line x1=\"3\" y1=\"12\" x2=\"3.01\" y2=\"12\"/><line x1=\"3\" y1=\"18\" x2=\"3.01\" y2=\"18\"/>'} %}"
    ),
    '#54701a966291': (
        "{% if premiumUnlocked is defined and (premiumUnlocked is truthy) and agendaEnabled is defined and (agendaEnabled is truthy) %}"
        "{% set vs_sbA = siteUrlBase|js_or('') %}"
    ),
    ' } ': '{% endif %}',
    '#2b0b46d693c5': (
        "{% if hasCirkel is defined and (hasCirkel is truthy) %}"
        "{% set vs_onCirkel = bodyClass is string and 'on-cirkel' in bodyClass %}"
        "{% set vs_sb = siteUrlBase|js_or('') %}"
    ),
    "= _alt === 'auto' ? ' vs-alleen-' + (v === 'reader' ? 'mobiel' : 'desktop') : '' ":
        "{{ (' vs-alleen-' ~ ('mobiel' if v == 'reader' else 'desktop')) if vs_alt == 'auto' else '' }}",
    '#f5a834bc5b0a': "{{ ('disabled aria-disabled=\"true\" tabindex=\"-1\" title=\"' ~ t('switch.reader_solo_only') ~ '\"')|raw if " + DOOD + " else '' }}",
    "= (!_dood(v) && !_neutral && !_gridStandaard) ? 'true' : 'false' ":
        "{{ 'true' if not " + DOOD + " and not (vs_neutral is truthy) and not (vs_gridStandaard is truthy) else 'false' }}",
    '- _icoon[v] ': '{{ vs_icoon[v]|raw }}',
    "= t('switch.' + v) ": "{{ t('switch.' ~ v) }}",
}
