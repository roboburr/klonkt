MAP = {
    '#c6644d771569': "{% set recentItems = hubRecent.items if (hubRecent is defined and (hubRecent is truthy) and (hubRecent.items is truthy)) else [] %}",
    '#acc314c358ab': "{% else %}",
    '#ed5763f14374': "{% for item in recentItems %}{% set queueAttr = item.queueAttr|js_or('') %}{% set badge = item.badge|js_or('') %}",
    '#ef0327a3e0e6': "{{ item.title|js_or(item.author.name)|js_or('Audio') }}",
    '#b6041e065d52': "{% elif item.tracks|length > 1 %}",
    '#41d8117252de': "{{ t('tl.hub_tracks_many', {'n': item.tracks|length}) }}",
}
