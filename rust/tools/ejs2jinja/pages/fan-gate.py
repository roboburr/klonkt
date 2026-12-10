# fan-gate.ejs: een vriendenpost voor wie niet ingelogd is en de site niet volgt.
NAV = ("{% with newerPost = (newerPost if newerPost is defined else none), olderPost = (olderPost if olderPost is defined else none) %}"
       "{% include \"partials/post-nav.html\" %}{% endwith %}")
MAP = {
    '#75dcedfd9e56': NAV,
    "= encodeURIComponent(fgNext || '/') ": "{{ fgNext|js_or('/')|encodeURIComponent }}",
}
