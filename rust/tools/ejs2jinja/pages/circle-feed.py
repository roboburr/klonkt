# circle-feed.ejs: de Cirkel, de posts van uitgelichte accounts en wat de
# site zelf boostte (routes/circle.rs).
MAP = {
    ' if (sites.length <= 5) { ': '{% if sites|length <= 5 %}',
    "= (s.name || '?').charAt(0).toUpperCase() ": "{{ s.name|js_or('?')|charAt(0)|toUpperCase }}",
    "= t('cfeed.count', { n: sites.length }) ": "{{ t('cfeed.count', {'n': sites|length}) }}",
}
