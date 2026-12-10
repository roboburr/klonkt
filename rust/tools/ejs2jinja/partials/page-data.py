# page-data.ejs: gegevens van de server voor een module, als JSON-blok.
MAP = {
    "- JSON.stringify(pageData).replace(/</g, '\\\\u003c') ": '{{ pageData|json_script }}',
}
