# post-card.ejs: een post in de tijdlijn. De preamble rekent src/cards.rs
# (post_card), met de namen uit de view zonder liggend streepje.
NAMES = ['base', 'external', 'href', 'ext', 'src', 'realCover', 'cVideo', 'cPoster', 'cImg', 'cAudio', 'cWave',
         'hasCover', 'title', 'typeLabel', 'isPinned', 'isBoost', 'isDraft', 'tags']
RENAME = {'_' + n: 'pc.' + n for n in NAMES}
MAP = {
    '#f3c27daf02f2': "{% set pc = post_card(post, siteUrlBase|js_or(''), t('fgate.title')) %}",
    '= post.published_at || post.created_at ': '{{ post.published_at|js_or(post.created_at) }}',
    '= _ddmmyyyy(post.published_at || post.created_at) ': '{{ post.published_at|js_or(post.created_at)|ddmmyyyy }}',
    '= _typeLabel.charAt(0).toUpperCase() + _typeLabel.slice(1) ': '{{ pc.typeLabel|charAt(0)|toUpperCase }}{{ pc.typeLabel|slice_from(1) }}',
}
