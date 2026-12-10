# archive.ejs: alle berichten per jaar en maand. De route (routes/posts.rs)
# geeft `grouped` al gesorteerd, als lijst van jaren met hun maanden.
RENAME = {'_archBase': 'arch_base'}
MAP = {
    " var _archBase = (typeof siteUrlBase !== 'undefined' && siteUrlBase) ? siteUrlBase : ''; ":
        "{% set arch_base = siteUrlBase|js_or('') %}",
    "= totalPosts === 1 ? t('parch.count_one', { n: totalPosts }) : t('parch.count_many', { n: totalPosts }) ":
        "{{ t('parch.count_one', {'n': totalPosts}) if totalPosts == 1 else t('parch.count_many', {'n': totalPosts}) }}",
    ' Object.keys(grouped).sort((a,b) => b - a).forEach(year => { ': '{% for g in grouped %}{% set year = g.year %}',
    ' Object.keys(grouped[year]).forEach(month => { ': '{% for m in g.months %}{% set month = m.month %}',
    ' grouped[year][month].forEach(post => { ': '{% for post in m.posts %}',
    ' }); ': '{% endfor %}',
}
