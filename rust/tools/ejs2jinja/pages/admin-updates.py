MAP = {
    " if (canCheck && canSelfUpdate) { ": '{% if (rustUpdater is truthy) %}\n      {% include "partials/admin-update-progress.html" %}\n    {% elif (canCheck is truthy) and (canSelfUpdate is truthy) %}',
    "= t('aupd.no_source') ": "{{ t('aupd.latest_failed') if (rustUpdater is truthy) else t('aupd.no_source') }}",
    "= t('aupd.help') ": "{{ progressCopy.help if (rustUpdater is truthy) else t('aupd.help') }}",
    '#6e638bba4a4e': "{{ t('aupd.behind_one', {'n': behind}) if behind == '1' else t('aupd.behind_many', {'n': behind}) }}",
    '#41cf720bd701': "{{ ('↻ ' ~ t('aupd.redeploy')) if (upToDate is truthy) else ('⬆ ' ~ t('aupd.update_now')) }}",
}

# De Rust-updater heeft een aparte console; de oorspronkelijke updater-view
# blijft beschikbaar voor installaties zonder een statusbestand.
def TRANSFORM(html):
    return '{% if (rustUpdater is truthy) %}{% include "partials/admin-update-console.html" %}{% else %}' + html + '{% endif -%}\n'
