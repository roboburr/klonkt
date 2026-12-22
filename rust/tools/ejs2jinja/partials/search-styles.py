import re

# Geen bijzonderheden: alles in deze view zet de omzetter zelf om.


# De opmaak staat in Rust één keer in assets/css/rust-design.css in plaats van
# bij elke paginawissel inline. parity.mjs haalt hetzelfde blok uit de Node-uitvoer.
STYLE_BLOCK = re.compile(r'\n<style>\n  /\* ── Het vlak: de balk bovenaan[\s\S]*?</style>\n?')


def TRANSFORM(html):
    html, n = STYLE_BLOCK.subn('', html, count=1)
    assert n == 1, 'search-styles: stijlblok niet gevonden'
    return html
