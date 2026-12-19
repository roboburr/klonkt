MAP = {
    '#6c68e73ccfeb': (
        "{% set _base = siteUrlBase if (siteUrlBase is defined and (siteUrlBase is truthy)) else '' %}"
        "{% set _canMutate = (canMutate is undefined or (canMutate is truthy)) %}"
        "{% set _log = log if (log is truthy) else {'tab': 'all', 'q': '', 'items': [], 'counts': {'all': 0, 'boosts': 0, 'likes': 0, 'replies': 0, 'posts': 0, 'follows': 0, 'blocks': 0}, 'total': 0, 'hasMore': false, 'nextOffset': 0} %}"
        "{% set _counts = _log.counts if (_log.counts is truthy) else {} %}"
        "{% set _tab = _log.tab|js_or('all') %}"
        "{% set _q = _log.q|js_or('') %}"
        "{% set _offset = offset if (offset is defined and (offset is number) and offset > 0) else 0 %}"
        "{% set _lang = lang if lang is defined else 'nl' %}"
        "{% set _baseTabs = [{'id': 'all', 'label': t('act.tab_all'), 'n': _counts.all|js_or(0)}, {'id': 'boosts', 'label': t('act.tab_boosts'), 'n': _counts.boosts|js_or(0)}, {'id': 'likes', 'label': t('act.tab_likes'), 'n': _counts.likes|js_or(0)}, {'id': 'replies', 'label': t('act.tab_replies'), 'n': _counts.replies|js_or(0)}, {'id': 'posts', 'label': t('act.tab_posts'), 'n': _counts.posts|js_or(0)}, {'id': 'follows', 'label': t('act.tab_follows'), 'n': _counts.follows|js_or(0)}] %}"
        "{% set _tabs = (_baseTabs + [{'id': 'blocks', 'label': t('act.tab_blocks'), 'n': _counts.blocks|js_or(0)}]) if ((_counts.blocks|js_or(0)) > 0 or _tab == 'blocks') else _baseTabs %}"
    ),
    '#ff79283e8fa7': "{{ actUrl(_base, tb.id, _q, 0, false) }}",
    '#757c3f107551': "{{ actUrl(_base, tb.id, _q, 0, true) }}",
    '#349548b9ac1a': "{{ actUrl(_base, _tab, '', 0, false) }}",
    '#ee1290a10e8b': "{{ actUrl(_base, _tab, '', 0, true) }}",
    '#e8f5699ae82b': "{{ t('act.empty_search') if (_q is truthy) else t('act.empty') }}",
    '#12aab75f38a2': "",
    '#4bb4d1db5bbe': (
        "{% for it in _log.items %}"
        "{% set _prevDk = actDayKey(_log.items[loop.index0 - 1].at) if loop.index0 > 0 else '' %}"
        "{% set dk = actDayKey(it.at) %}"
        "{% if dk != _prevDk %}{% set dl = actDayLabel(it.at, _lang) %}{% if (dl is truthy) %}"
    ),
    '#e3d97d75aebd': "{% endif %}{% endif %}{% set icClass = 'act-kind--' ~ it.kind %}",
    '#6c09ab645b2f': (
        "{% if it.kind == 'boost' %}{{ t('act.kind_boost') }}"
        "{% elif it.kind == 'like' %}{{ t('act.kind_like') }}"
        "{% elif it.kind == 'dm' %}{{ t('act.kind_help') if (it.helpRequest is truthy) else (t('act.kind_wave') if (it.wave is truthy) else t('act.kind_dm')) }}"
        "{% elif it.kind == 'reply' %}{{ t('act.kind_reply') }}"
        "{% elif it.kind == 'post' %}{{ t('act.kind_post') }}"
        "{% elif it.kind == 'follow' %}{{ t('act.kind_follow') }}"
        "{% elif it.kind == 'block' %}{{ t('act.kind_block') }}{% endif %}"
    ),
    '#5b9ef60b662d': "{{ actTimeShort(it.at) }}",
    '#e630eb100267': "{% if (it.kind == 'boost' or it.kind == 'like') and (it.targetUri is truthy) and test('^https?://', it.targetUri) and (_canMutate is truthy) %}",
    '#3dbc09b48f9e': "{{ t('act.undo_boost') if it.kind == 'boost' else t('act.undo_like') }}",
    '#31f402bb668e': "{% if _offset > 0 %}{% set prevOff = (_offset - 40) if _offset > 40 else 0 %}",
    '#2c7fda99ce0f': "{{ actUrl(_base, _tab, _q, prevOff, false) }}",
    '#cd9b820361c0': "{{ actUrl(_base, _tab, _q, prevOff, true) }}",
    '#6c1e54b0c298': "{{ actUrl(_base, _tab, _q, _log.nextOffset, false) }}",
    '#1592365ae216': "{{ actUrl(_base, _tab, _q, _log.nextOffset, true) }}",
    "= _tab === tb.id ? ' is-active' : '' ": "{{ ' is-active' if _tab == tb.id else '' }}",
    ' if (_tab === tb.id) { ': "{% if _tab == tb.id %}",
    ' if (it.actorHandle && it.actorHandle !== it.actorName) { ': "{% if (it.actorHandle is truthy) and it.actorHandle != it.actorName %}",
}
