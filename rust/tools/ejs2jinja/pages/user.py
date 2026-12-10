# user.ejs: een auteur en zijn posts op deze site (routes/listings.rs).
MAP = {
    "= posts.length ": "{{ posts|length }}",
    "= posts.length === 1 ? t('pusr.post_one') : t('pusr.post_many') ":
        "{{ t('pusr.post_one') if posts|length == 1 else t('pusr.post_many') }}",
    "= t('pusr.joined', { date: formatDate(author.created_at) }) ": "{{ t('pusr.joined', {'date': formatDate(author.created_at)}) }}",
    "= p.title || t('pusr.untitled') ": "{{ p.title|js_or(t('pusr.untitled')) }}",
}
