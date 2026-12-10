# epk.ejs: de perskit. De duur van een nummer (`fmtDur`) rekent de route al
# uit, als `epk_dur`. `/^https?:\/\//i` zonder de Unicode-gevalsregels van
# `(?i)` in Rust (daar is `ſ` een `s`).
RENAME = {'_accent': 'epk_accent', '_photo': 'epk_photo', '_isMail': 'epk_isMail', '_isUrl': 'epk_isUrl'}
MAP = {
    '#60420e6a5e76': ("{% set epk_accent = site.accent if (site is truthy) and (site.accent is truthy) else '' %}"
                      "{% set epk_photo = site.profile_photo if (site is truthy) and (site.profile_photo is truthy) else '' %}"
                      "{% set epk_isMail = (epkContact is truthy) and includes(epkContact, '@') and not includes(epkContact, ' ') %}"
                      "{% set epk_isUrl = (epkContact is truthy) and test('^[Hh][Tt][Tt][Pp][Ss]?://', epkContact) %}"),
    # Geëscaped geschreven, zoals in Node (`<%=`).
    '#0a3904ae4c44': "{{ ('style=\"--epk-accent:' ~ (epk_accent|js_string) ~ '\"') if epk_accent is truthy else '' }}",
    ' epkTracks.forEach(function(t, i){ ': '{% for t in epkTracks %}{% set i = loop.index0 %}',
    '= i + 1 ': '{{ i + 1 }}',
    '= fmtDur(t.duration) ': '{{ t.epk_dur }}',
}
