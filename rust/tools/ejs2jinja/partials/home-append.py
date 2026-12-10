# home-append.ejs: "meer laden" op de voorpagina.
MAP = {
    '#1a31d3762990': (
        "{% with hasMore = hasMore, nextOffset = nextOffset, moreBase = moreBase, moreTarget = '#post-list',"
        " morePath = (morePath if morePath is defined else '/'), oob = true %}{% include \"partials/load-more.html\" %}{% endwith %}"
    ),
}
