MAP = {
    '#f0fa6bafc333': "{{ site.mb_artist_name|js_or(site.mb_artist_id)|js_or('') }}",
    '#a5b79008ff12': "{{ site.publisher_name|js_or(site.title)|js_or('') }}",
    '#baca487225a5': "{% with pageData = {'mb_busy': t('aseo.mb_busy'), 'mb_fail': t('aseo.mb_fail'), 'mb_none': t('aseo.mb_none'), 'mb_open': t('aseo.mb_open'), 'mb_pick': t('aseo.mb_pick'), 'mb_verified': t('aseo.mb_verified'), 'mb_unverified': t('aseo.mb_unverified'), 'mb_checking': t('aseo.mb_checking')} %}{% include \"partials/page-data.html\" %}{% endwith %}",
}
