# nsfw-veil.ejs: de sluier over een gevoelig beeld.
MAP = {
    "= cw || t('post.nsfw_warning') ": "{{ cw|js_or(t('post.nsfw_warning')) }}",
}
