#!/usr/bin/env python3
"""De EJS-views van Node als minijinja-templates voor Rust (zie src/view.rs).

Streng: elke tag in een view wordt automatisch omgezet als hij eenvoudig is
(een naam, `_e(x)`, `t('sleutel')`, een eenvoudige if of forEach), en staat
anders in de tabel van die view onder `ejs2jinja/<view>.py`. Wat geen van
beide is, is een fout: er belandt niets half vertaald in een template. Een
lange tag staat in de tabel onder een hash van zijn tekst, zodat een wijziging
in de view hier opvalt in plaats van stil verkeerd te gaan.

Gebruik (vanuit rust/):
  python3 tools/ejs2jinja.py           alle views met een tabel omzetten
  python3 tools/ejs2jinja.py --check   alleen kijken of de templates nog
                                       kloppen met de views (exit 1 als niet)

Een tabel kent:
  SKIP_TAGS = n   de eerste n tags weglaten (in Rust uitgerekend, zie shell.rs)
  RENAME = {...}  lokale namen van de view, met een voorvoegsel; een
                  `{% set %}` ziet een ingesloten template ook, een `const` in
                  EJS niet
  MAP = {...}     tag (soort-teken plus tekst, of '#' en de hash) -> Jinja
  SUFFIX = '...'  achteraan, om een blok te sluiten dat de tabel opende (een
                  vroege `return` in EJS)
  PREFIX = '...'  vooraan: `{% set %}`s die voor de hele view gelden (geen
                  blokken)
  TRANSFORM = functie voor gerichte Rust-specifieke wijzigingen in de gegenereerde view
"""
import hashlib
import re
import sys

TAG = re.compile(r'<%([#=_-]?)(.*?)([-_]?)%>', re.S)
IDENT = r'[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*'


def load(path):
    ns = {}
    exec(open(path).read(), ns)
    return ns.get('SKIP_TAGS', 0), ns.get('MAP', {}), ns.get('RENAME', {}), ns.get('SUFFIX', ''), ns.get('PREFIX', ''), ns.get('TRANSFORM')


def rename(s, ren):
    for a, b in ren.items():
        s = re.sub(r'(?<![\w$.])' + re.escape(a) + r'(?![\w$])', b, s)
    return s


def cond(js, ren):
    """Een eenvoudige JS-voorwaarde naar Jinja, met de waarheid van JS."""
    s = js.strip()
    s = re.sub(r'\blocals\.', '', s)
    s = rename(s, ren)
    s = re.sub(r"typeof\s+(" + IDENT + r")\s*!==\s*'undefined'", r'\1 is defined', s)
    s = re.sub(r"typeof\s+(" + IDENT + r")\s*===\s*'undefined'", r'\1 is undefined', s)
    s = re.sub(r"(" + IDENT + r")\.length\b", r'\1|length', s)
    toks = re.findall(r"\s+|&&|\|\||!==|===|!|\(|\)|'[^']*'|\"[^\"]*\"|" + IDENT + r"(?: is (?:un)?defined)?|\d+|>|<|\|length|.", s)
    if ''.join(toks) != s:
        return None
    out = []
    i = 0
    while i < len(toks):
        t = toks[i]
        if t.isspace():
            out.append(' ')
        elif t == '&&':
            out.append(' and ')
        elif t == '||':
            out.append(' or ')
        elif t == '!':
            out.append(' not ')
        elif t in ('===', '!=='):
            out.append(' == ' if t == '===' else ' != ')
        elif t in ('(', ')', '>', '<', '|length') or re.fullmatch(r"\d+|'[^']*'|\"[^\"]*\"", t):
            out.append(t)
        elif re.fullmatch(IDENT + r' is (?:un)?defined', t):
            out.append(t)
        elif re.fullmatch(IDENT, t):
            # Gevolgd door een vergelijking of |length: de waarde zelf.
            nxt = ''.join(x for x in toks[i + 1:i + 3] if not x.isspace())
            # Een aanroep (`f(x)`) is geen eenvoudige voorwaarde.
            if nxt.startswith('('):
                return None
            if nxt.startswith(('===', '!==', '|length', '>', '<')):
                out.append(t)
            else:
                out.append('(' + t + ' is truthy)')
        else:
            return None
        i += 1
    return re.sub(r'\s+', ' ', ''.join(out)).strip()


def tag_hash(key):
    return '#' + hashlib.sha1(key.encode()).hexdigest()[:12]


def include_with(b, ren):
    """`include('./x', { k: v })`: de data van de ouder plus k, zoals EJS."""
    m = re.fullmatch(r"include\(\s*'([^']+)'\s*(?:,\s*(locals|\{(.*)\}))?\s*\)\s*;?", b, re.S)
    if not m:
        return None
    name = re.sub(r'^(\./|\.\./)', '', m.group(1))
    path = name if name.startswith(('partials/', 'pages/')) else 'partials/' + name
    inc = '{% include "' + path + '.html" %}'
    if m.group(3) is None:
        return inc
    pairs = []
    for part in [x.strip() for x in m.group(3).split(',') if x.strip()]:
        kv = re.fullmatch(r"(\w+)\s*:\s*(" + IDENT + r"|'[^']*'|true|false|\d+)", part)
        if not kv:
            return None
        k, v = kv.group(1), kv.group(2)
        if k == 't' and v == 't':
            continue
        v = rename(v, ren) if re.fullmatch(IDENT, v) else v
        pairs.append(k + ' = ' + v)
    return '{% with ' + ', '.join(pairs) + ' %}' + inc + '{% endwith %}'


def simple_out(js, ren, kind):
    """`x`, `_e(x)`, `JSON.stringify(x)` of `x || 'tekst'`; anders niets."""
    s = re.sub(r'\blocals\.', '', js.strip())
    s = rename(s, ren)
    if re.fullmatch(IDENT, s):
        return s + (' }}' if kind == '=' else '|raw }}')
    m = re.fullmatch(r'_e\((' + IDENT + r')\)', s)
    if m and kind == '-':
        return m.group(1) + '|attr }}'
    m = re.fullmatch(r'JSON\.stringify\((' + IDENT + r')\)', s)
    if m and kind == '-':
        return m.group(1) + '|json }}'
    end = ' }}' if kind == '=' else '|raw }}'
    m = re.fullmatch(r"(avatar|thumb)\((" + IDENT + r"),\s*(\d+)\)", s)
    if m:
        return m.group(1) + '(' + m.group(2) + ', ' + m.group(3) + ')' + end
    m = re.fullmatch(r"(formatDate|formatDateTime)\((" + IDENT + r")\)", s)
    if m:
        return m.group(1) + '(' + m.group(2) + ')' + end
    m = re.fullmatch(r"(" + IDENT + r")\.charAt\(0\)\.toUpperCase\(\)", s)
    if m:
        return m.group(1) + '|charAt(0)|toUpperCase' + end
    m = re.fullmatch(r"(" + IDENT + r")\.toUpperCase\(\)", s)
    if m:
        return m.group(1) + '|toUpperCase' + end
    m = re.fullmatch(r"encodeURIComponent\((" + IDENT + r")\)", s)
    if m:
        return m.group(1) + '|encodeURIComponent' + end
    m = re.fullmatch(r"(" + IDENT + r")\s*\|\|\s*('[^']*')", s)
    if m:
        return m.group(1) + '|js_or(' + m.group(2) + ')' + end
    # (typeof x !== 'undefined' && x) ? x : ''
    m = re.fullmatch(r"\(typeof (" + IDENT + r") !== 'undefined' && \1\) \? \1 : ''", s)
    if m:
        return m.group(1) + "|js_or('')" + end
    # asset('/assets/...'): de URL met de hash van de inhoud (core/src/assets.rs).
    m = re.fullmatch(r"asset\(('/assets/[^']*')\)", s)
    if m:
        return 'asset(' + m.group(1) + ')' + end
    m = re.fullmatch(r"jsonScript\((" + IDENT + r")\)", s)
    if m and kind == '-':
        return m.group(1) + '|json_script|raw }}'
    m = re.fullmatch(r"jsonScript\(\{\s*imports:\s*assetImports\(\)\s*\}\)", s)
    if m and kind == '-':
        return '{"imports": assetImports()}|json_script|raw }}'
    # t('sleutel') en t('sleutel', { k: x, ... })
    m = re.fullmatch(r"t\(('[\w.]+')(?:,\s*\{(.*)\})?\s*\)", s, re.S)
    if m:
        args = m.group(1)
        if m.group(2) is not None:
            pairs = []
            for part in [x.strip() for x in m.group(2).split(',') if x.strip()]:
                kv = re.fullmatch(r"(\w+)\s*:\s*(" + IDENT + r"|'[^']*')", part)
                if not kv:
                    return None
                pairs.append("'" + kv.group(1) + "': " + kv.group(2))
            args += ', {' + ', '.join(pairs) + '}'
        return 't(' + args + ')' + end
    # voorwaarde ? 'a' : 'b' (of een naam)
    lit = r"'[^']*'|\"[^\"]*\"|" + IDENT
    m = re.fullmatch(r"(.+?)\s*\?\s*(" + lit + r")\s*:\s*(" + lit + r")", s, re.S)
    if m:
        c = cond(m.group(1).strip().removeprefix('(').removesuffix(')') if m.group(1).strip().startswith('(') and m.group(1).strip().endswith(')') else m.group(1), ren)
        if c is not None:
            return '(' + m.group(2) + ' if ' + c + ' else ' + m.group(3) + ')' + end
    return None


def convert(src, table):
    skip, mapping, ren, suffix, prefix, transform = table
    out, stack, missing = [prefix], [], []
    pos = 0
    n = 0
    # De witruimte die EJS weghaalt: `-%>` slikt de regelovergang erna in,
    # `_%>` de spaties en tabs erna, `<%_` die ervoor.
    trim = ''

    def trimmed(text, after, before=''):
        if after == '-':
            text = re.sub(r'^(?:\r\n|\r|\n)', '', text)
        elif after == '_':
            text = re.sub(r'^[ \t]*', '', text)
        if before == '_':
            text = re.sub(r'[ \t]*$', '', text)
        return text

    for m in TAG.finditer(src):
        text = trimmed(src[pos:m.start()], trim, m.group(1))
        if re.search(r'\{\{|\{%|\{#', text):
            text = '{% raw %}' + text + '{% endraw %}'
        out.append(text)
        pos = m.end()
        trim = m.group(3)
        n += 1
        if n <= skip:
            # Uitgerekend in Rust; alleen MOD_V blijft hier, naast de rest van
            # de shell, zodat hij met shell.ejs mee kan.
            mod_v = re.search(r'const MOD_V = (\d+);', m.group(2))
            if mod_v:
                out.append('{% set shell_MOD_V = ' + mod_v.group(1) + ' %}')
            continue
        kind, body = m.group(1), m.group(2)
        key = kind + body
        b = body.strip()
        if key in mapping or tag_hash(key) in mapping:
            rep = mapping.get(key, mapping.get(tag_hash(key)))
            out.append(rep)
            opens = re.findall(r'\{%-?\s*(if|for|with)\b', rep)
            closes = re.findall(r'\{%-?\s*end(if|for|with)\b', rep)
            # Alleen blokken die de vervanging opent en niet zelf sluit.
            depth = len(opens) - len(closes)
            if depth > 0:
                stack.extend(opens[len(closes):])
            elif depth < 0:
                for _ in range(-depth):
                    stack.pop()
            continue
        if kind == '#':
            out.append('{#' + body.replace('#}', '# }') + '#}')
            continue
        if kind in ('=', '-'):
            inc = include_with(b, ren) if kind == '-' else None
            if inc:
                out.append(inc)
                continue
            e = simple_out(b, ren, kind)
            if e is None:
                missing.append(key)
                out.append('{# ONTBREEKT #}')
                continue
            out.append('{{ ' + e)
            continue
        m_each = re.fullmatch(r'(' + IDENT + r')\.forEach\(\s*(?:function\s*\(\s*(\w+)\s*\)|\(?\s*(\w+)\s*\)?\s*=>)\s*\{', b)
        if m_each:
            out.append('{% for ' + (m_each.group(2) or m_each.group(3)) + ' in ' + rename(re.sub(r'\blocals\.', '', m_each.group(1)), ren) + ' %}')
            stack.append('for')
            continue
        m_if = re.fullmatch(r'if\s*\((.*)\)\s*\{', b, re.S)
        m_elif = re.fullmatch(r'\}\s*else\s+if\s*\((.*)\)\s*\{', b, re.S)
        if re.fullmatch(r'\}\s*else\s*\{', b):
            out.append('{% else %}')
        elif m_if or m_elif:
            c = cond((m_if or m_elif).group(1), ren)
            if c is None:
                missing.append(key)
                out.append('{# ONTBREEKT #}')
                if m_if:
                    stack.append('if')
                continue
            out.append(('{% if ' if m_if else '{% elif ') + c + ' %}')
            if m_if:
                stack.append('if')
        elif re.fullmatch(r'\}\s*\)?\s*;?', b) and stack:
            kind_ = stack.pop()
            out.append('{% end' + kind_ + ' %}')
        else:
            missing.append(key)
            out.append('{# ONTBREEKT #}')
    tail = trimmed(src[pos:], trim)
    if re.search(r'\{\{|\{%|\{#', tail):
        tail = '{% raw %}' + tail + '{% endraw %}'
    out.append(tail)
    # Wat een vroege `return` in EJS afbrak: de blokken die de tabel opende.
    out.append(suffix)
    for _ in re.findall(r'\{%-?\s*end(?:if|for|with)\b', suffix):
        stack.pop()
    if stack:
        missing.append('open blokken: ' + ' '.join(stack))
    result = ''.join(out)
    if transform is not None and not missing:
        result = transform(result)
    return result, missing


def main():
    import os
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    tables = os.path.join(root, 'tools', 'ejs2jinja')
    views = os.path.join(root, '..', 'src', 'views')
    out_dir = os.path.join(root, 'templates')
    check = '--check' in sys.argv[1:]
    failed = 0
    for base, _, files in sorted(os.walk(tables)):
        for f in sorted(files):
            if not f.endswith('.py'):
                continue
            name = os.path.relpath(os.path.join(base, f), tables)[:-3]
            src = open(os.path.join(views, name + '.ejs')).read()
            res, missing = convert(src, load(os.path.join(base, f)))
            for k in missing:
                print(name + ': ONTBREEKT ' + tag_hash(k) + ': ' + repr(k[:160]))
            failed += len(missing)
            target = os.path.join(out_dir, name + '.html')
            if check:
                current = open(target).read() if os.path.exists(target) else None
                if current != res:
                    print(name + ': het template loopt achter op de view')
                    failed += 1
            elif not missing:
                os.makedirs(os.path.dirname(target), exist_ok=True)
                open(target, 'w').write(res)
    if failed:
        sys.exit(1)


if __name__ == '__main__':
    main()
