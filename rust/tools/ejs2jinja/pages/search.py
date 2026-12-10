# search.ejs: de zoekpagina, het zoekvlak open met de resultaten erin
# (routes/search.rs).
MAP = {
    "- include('../partials/search-surface', Object.assign({}, locals, { mode: 'page' })) ":
        "{% with mode = 'page' %}{% include \"partials/search-surface.html\" %}{% endwith %}",
}
