MAP = {
    '#a797e96870c5': "{{ t('msg.guard_accepted') if success == 'guardian_accepted' else (t('msg.guard_rejected') if success == 'guardian_rejected' else (t('msg.reply_sent') if success == 'reply_sent' else success)) }}",
    '#cfd7ed002d00': "{{ t('msg.guard_failed') if error == 'guardianship' else (t('msg.reply_empty') if error == 'reply_empty' else (t('msg.reply_failed') if (error == 'reply_failed' or error == 'reply_target') else error)) }}",
    '#695e9b758140': "{% for o in guardianOffers %}",
    '#ae68a184e020': "{{ o['shaer:candidateHandle']|js_or(o['shaer:candidate']) }}",
    '#d815be7e8206': "{{ moreBase|js_or('') }}",
    '#6926d774eba0': "{% set _defaultKind = 'conv' if (dashboard is defined and (dashboard is truthy)) else 'all' %}",
    '#54ef8e678c6e': "{% set _seen = seenAt if (seenAt is defined and (seenAt is truthy)) else 0 %}",
    '#1e24ddfd664d': "{% for n in items %}",
}

# De opmaak van de Rust-gesprekken wijkt bewust af van de Node-view.
SUFFIX = '{% include "partials/rust-chat-style.html" -%}\n'


def TRANSFORM(html):
    return html.replace('<div class="alert" style="display:flex;align-items:center;gap:12px;flex-wrap:wrap;border-left:3px solid #ff6b35;">', '<div class="alert msg-guardian-offer" style="display:flex;align-items:center;gap:12px;flex-wrap:wrap;">', 1)
