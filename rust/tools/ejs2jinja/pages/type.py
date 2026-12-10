# type.ejs: de posts van één soort (routes/listings.rs).
MAP = {
    "= type.charAt(0).toUpperCase() + type.slice(1) ": "{{ type[:1]|upper }}{{ type[1:] }}",
    "= posts.length === 1 ? t('ptype.count_one', { n: posts.length }) : t('ptype.count_many', { n: posts.length }) ":
        "{{ t('ptype.count_one', {'n': posts|length}) if posts|length == 1 else t('ptype.count_many', {'n': posts|length}) }}",
    "= p.title || t('ptype.untitled') ": "{{ p.title|js_or(t('ptype.untitled')) }}",
}
