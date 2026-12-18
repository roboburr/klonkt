MAP = {
    '#1672d40d0a2e': '{% for s in sites %}',
    '#b2e1f057a7a2': "{{ 'selected' if s.slug == state.site else '' }}",
    '- JSON.stringify(state) ': '{{ state|json|raw }}',
}

