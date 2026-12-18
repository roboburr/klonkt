MAP = {
    '#6e638bba4a4e': "{{ t('aupd.behind_one', {'n': behind}) if behind == '1' else t('aupd.behind_many', {'n': behind}) }}",
    '#41cf720bd701': "{{ ('↻ ' ~ t('aupd.redeploy')) if (upToDate is truthy) else ('⬆ ' ~ t('aupd.update_now')) }}",
}
