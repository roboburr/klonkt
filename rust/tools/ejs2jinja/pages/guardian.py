MAP = {
    '#1672d40d0a2e': '{% for s in sites %}',
    '#b2e1f057a7a2': "{{ 'selected' if s.slug == state.site else '' }}",
    '- JSON.stringify(state) ': '{{ state|json|raw }}',
}



def TRANSFORM(html):
    return html.replace('<link rel="stylesheet" href="/guardian/app.css">', '<link rel="stylesheet" href="/guardian/app.css">\n  <link data-rust-design rel="stylesheet" href="/assets/css/rust-design.css?v={{ assetVersion|js_or(\'1\') }}">', 1)
