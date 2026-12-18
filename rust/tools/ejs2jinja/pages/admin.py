MAP = {
    '#059765f81e12': "{% set _premOn = (premiumEnabled is defined and (premiumEnabled is truthy)) %}{% set _premActive = _premOn and (isPremium is defined and (isPremium is truthy)) %}{% set _premCls = 'on' if _premActive else ('off' if _premOn else 'free') %}{% set _premLbl = ('★ ' ~ t('adash.prem_active')) if _premActive else (('⚠ ' ~ t('adash.prem_unlinked')) if _premOn else t('adash.prem_layeroff')) %}",
    '#a0f79fb620ad': "{% set _drafts = posts|selectattr('isDraft')|list|length %}",
    '#e42e3ca32613': "{{ t('admin.draft')|lower }}",
}
