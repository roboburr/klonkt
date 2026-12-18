MAP = {
    '#a0f79fb620ad': "{% set _drafts = posts|selectattr('isDraft')|list|length %}",
    '#6abaa8f8fa9f': "{% set _lblBadge = t('myst.draft_badge') %}{% set _lblUntitled = t('myst.untitled') %}{% set _lblEdit = t('myst.edit') %}{% set _lblView = t('myst.view') %}",
    '#dd7804d67973': "{{ t('myst.draft_count_one', {'n': _drafts}) if _drafts == 1 else t('myst.draft_count_many', {'n': _drafts}) }}",
    '#8f5c0b7f9e0d': "{{ p.title|js_or(_lblUntitled) }}",
}
