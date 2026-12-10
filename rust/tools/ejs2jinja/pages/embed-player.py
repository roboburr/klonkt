# embed-player.ejs: de speler voor in een iframe, zonder de shell.
MAP = {
    ' embedTracks.forEach(function(t, i){ ': '{% for t in embedTracks %}{% set i = loop.index0 %}',
    '= i+1 ': '{{ i + 1 }}',
    '= t.duration || 0 ': '{{ t.duration|js_or(0) }}',
    # BEWUST ANDERS DAN NODE: `<%- JSON.stringify(embedTracks) %>` liet een
    # titel met `</script>` uit het script breken. `json_script` schrijft `<`
    # als `<`.
    '- JSON.stringify(embedTracks) ': '{{ embedTracks|json_script }}',
}
