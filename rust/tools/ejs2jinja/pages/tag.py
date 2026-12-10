# tag.ejs: de openbare posts met een tag (routes/listings.rs).
MAP = {
    "= posts.length === 1 ? t('ptag.count_one', { n: posts.length }) : t('ptag.count_many', { n: posts.length }) ":
        "{{ t('ptag.count_one', {'n': posts|length}) if posts|length == 1 else t('ptag.count_many', {'n': posts|length}) }}",
    "= p.title || t('ptag.untitled') ": "{{ p.title|js_or(t('ptag.untitled')) }}",
}
