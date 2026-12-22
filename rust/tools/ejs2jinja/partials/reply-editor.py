# reply-editor.ejs: de antwoord-editor onder een reactie (alleen voor de
# beheerder). `locals.__reAssets` was in Node een vlag op de kopie van de
# locals die een include krijgt; hier geeft de aanroeper `reAssets` mee.
RENAME = {'_reInitHtml': 're_initHtml', '_reInitText': 're_initText', '_reNoAttach': 're_noAttach',
          '_reParts': 're_parts', '_reLang': 're_lang'}
LANGS = ("[['en','English'],['nl','Nederlands'],['de','Deutsch'],['fr','Français'],['es','Español'],['it','Italiano'],"
         "['pt','Português'],['pl','Polski'],['ru','Русский'],['uk','Українська'],['sv','Svenska'],['da','Dansk'],"
         "['nb','Norsk'],['fi','Suomi'],['tr','Türkçe'],['ja','日本語'],['zh','中文'],['ar','العربية']]")
MAP = {
    " var _reInitHtml = (typeof initialHtml !== 'undefined' && initialHtml) || ''; ":
        "{% set re_initHtml = initialHtml|js_or('') if initialHtml is defined else '' %}",
    " var _reInitText = (typeof initialText !== 'undefined' && initialText) || ''; ":
        "{% set re_initText = initialText|js_or('') if initialText is defined else '' %}",
    " var _reNoAttach = (typeof noAttach !== 'undefined' && noAttach); ":
        "{% set re_noAttach = noAttach is defined and (noAttach is truthy) %}",
    " var _reParts = (typeof participants !== 'undefined' && participants && participants.length) ? participants : null; ":
        "{% set re_parts = participants if participants is defined and (participants is truthy) and (participants|length is truthy) else none %}",
    " var _reLang = (typeof defaultLang !== 'undefined' && defaultLang) || (typeof lang !== 'undefined' ? lang : 'en'); ":
        "{% set re_lang = defaultLang if defaultLang is defined and (defaultLang is truthy) else (lang if lang is defined else 'en') %}",
    " (typeof hiddenFields !== 'undefined' ? hiddenFields : []).forEach(function (h) { ":
        "{% for h in (hiddenFields if hiddenFields is defined else []) %}",
    ' }); ': '{% endfor %}',
    '= JSON.stringify(_reParts) ': '{{ re_parts|stringify }}',
    "= p.handle && p.handle[0] === '@' ? p.handle : '@' + p.handle ":
        "{{ p.handle if (p.handle is truthy) and (p.handle|charAt(0)) == '@' else '@' ~ (p.handle|String) }}",
    '= typeof rows !== \'undefined\' ? rows : 3 ': '{{ rows if rows is defined else 3 }}',
    '#0b68fb06f1fd': '{% for l in ' + LANGS + ' %}',
    '= l[0] ': '{{ l[0] }}',
    "= l[0] === _reLang ? 'selected' : '' ": "{{ 'selected' if l[0] == re_lang else '' }}",
    '= l[1] ': '{{ l[1] }}',
    ' if (!locals.__reAssets) { locals.__reAssets = 1; ': '{% if not (reAssets is defined and (reAssets is truthy)) %}',
    ' } ': '{% endif %}',
}


def TRANSFORM(html):
    emoji = '''    <button type="button" data-re-emoji title="Emoji" aria-label="Emoji" aria-expanded="false" hidden><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M8 14a4 4 0 0 0 8 0M9 10h.01M15 10h.01"/></svg></button>
'''
    return html.replace('    {% if not (re_noAttach is truthy) %}', emoji + '    {% if not (re_noAttach is truthy) %}', 1)
