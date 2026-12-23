MAP = {
    '#27bfbc44ff7b': "{% set inDashboard = (dashboard is defined and (dashboard is truthy)) %}",
    '#96be4c8cb689': "{{ feedUrl({'offset': offset}) if feedUrl is defined else '' }}",
    '#d1908f5c60ea': "{% if (inDashboard is truthy) and (selectedActor is defined and (selectedActor is truthy)) %}{% set account = selectedActor %}",
    '#c98dd8f4663c': "{{ account.name|replace('@', '')|slice16(1)|toUpperCase }}",
    '#a002c7632758': "{{ t('msg.no_match') if ((inDashboard is truthy) and ((q is truthy) or (actor is truthy) or filter != 'latest')) else t('tl.empty') }}",
    '#e134232d9027': "{% if (offset is truthy) %}{% set prev = feedUrl({'offset': (offset - pageSize) if offset > pageSize else 0}) if feedUrl is defined else '' %}",
    '#b6e50dfcdebd': "{% if (hasMore is truthy) %}{% set next = feedUrl({'offset': offset + pageSize}) if feedUrl is defined else '' %}",
    '#29d5798958f0': "{% with pageData = {'readMore': t('tl.read_more'), 'showLess': t('tl.show_less')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
    ' if (account.handle && account.handle !== account.name) { ': "{% if (account.handle is truthy) and account.handle != account.name %}",
}



# Voor het dashboard worden de volgende berichten door HTMX uit de gewone
# feedfragmenten geselecteerd. De pager wordt afzonderlijk vervangen. Rust
# laadt 24 posts per keer (DASHBOARD_PAGE in social-web/src/routes/messages.rs).
# Meer laden is een bewuste handeling, zoals in Node (shaer-1log): de knop,
# drie keer spatie of doortrekken (load-more-gesture.js, via data-load-more).
def TRANSFORM(html):
    start = html.index('  {% if (inDashboard is truthy) and ((offset is truthy) or (hasMore is truthy)) %}')
    end = html.index('\n\n{% include "partials/tl-styles.html" %}', start)
    return html[:start] + '''  {% if (inDashboard is truthy) and ((offset is truthy) or (hasMore is truthy) or (dashboardAppend is truthy)) %}
  <nav id="fd-feed-pager"{% if (dashboardAppend is truthy) %} data-fd-feed-appended{% endif %} class="fd-pager" aria-label="Krant doorbladeren" hx-target="#reader-feed" hx-swap="outerHTML" hx-sync="#reader-feed:replace">
    {% if (dashboardAppend is truthy) %}{% set latest = feedUrl({'offset': 0}) %}
      <a class="btn fd-load-more-btn" href="{{ latest }}" hx-get="{{ latest }}">{{ t('tl.dashboard_latest') }}</a>
    {% elif (offset is truthy) %}{% set prev = feedUrl({'offset': (offset - pageSize) if offset > pageSize else 0}) if feedUrl is defined else '' %}
      <a class="btn fd-load-more-btn" href="{{ prev }}" hx-get="{{ prev }}">← Vorige</a>{% endif %}
    {% if (hasMore is truthy) %}{% set next = feedUrl({'offset': nextOffset}) if feedUrl is defined else '' %}
      <a class="btn fd-load-more-btn" data-load-more href="{{ next }}" hx-get="{{ next }}&amp;append=1"
         data-fd-feed-more hx-target="#tl-feed" hx-swap="beforeend show:none"
         hx-select="#tl-feed > li" hx-select-oob="#fd-feed-pager" hx-sync="#reader-feed:drop"
         hx-indicator="this" hx-disabled-elt="this">{{ t('feed.load_more') }} ↓</a>{% endif %}
  </nav>{% endif %}''' + html[end:]
