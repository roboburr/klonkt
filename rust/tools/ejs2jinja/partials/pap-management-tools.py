MAP = {
    '#2746c7466a38': "{% for item in storage %}{% set label = item.label %}{% set count = item.count %}{% set bytes = item.bytes %}",
    '#6723156fdd45': "{{ toLocaleMiB(bytes, lang) }}",
}
