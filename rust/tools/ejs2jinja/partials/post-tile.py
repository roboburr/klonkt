# post-tile.ejs: een post in het grid. De preamble rekent src/cards.rs
# (post_tile).
NAMES = ['tileHue', 'isPinned', 'isBoost', 'hasCover', 'cVideo', 'cPoster', 'cImg', 'cAudio', 'cWave', 'showCover',
         'title', 'typeLabel', 'src', 'base', 'external', 'href', 'ext']
RENAME = {'_' + n: 'pt.' + n for n in NAMES}
MAP = {
    '#c1e9049122c2': "{% set pt = post_tile(post, siteUrlBase|js_or(''), t('fgate.title')) %}",
}
