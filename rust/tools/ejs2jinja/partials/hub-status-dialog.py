MAP = {
    '#eb0687202a09': (
        "{% if (hub is defined and (hub is truthy)) and (canMutate is truthy) and not (movedTo is defined and (movedTo is truthy)) %}"
        "{% set _hubStrings = {"
        "'addBtn': t('tl.hub_add_btn'), 'onBtn': t('tl.hub_on_btn'), 'checkingBtn': t('tl.hub_checking_btn'),"
        "'submitting': t('tl.hub_submitting'), 'verified': t('tl.hub_verified_artist'),"
        "'tracksOne': t('tl.hub_tracks_one'), 'tracksMany': t('tl.hub_tracks_many'),"
        "'leaving': t('tl.hub_leaving'), 'leaveBtn': t('tl.hub_leave_btn'),"
        "'states': {"
        "'idle': {'title': t('tl.hub_state_idle_title'), 'desc': t('tl.hub_state_idle_desc')},"
        "'checking': {'title': t('tl.hub_state_checking_title'), 'desc': t('tl.hub_state_checking_desc')},"
        "'syncing': {'title': t('tl.hub_state_syncing_title'), 'desc': t('tl.hub_state_syncing_desc')},"
        "'pending_guardian': {'title': t('tl.hub_state_guardian_title'), 'desc': t('tl.hub_state_guardian_desc')},"
        "'live': {'title': t('tl.hub_state_live_title'), 'desc': t('tl.hub_state_live_desc')}"
        "}} %}"
        "{% set _initState = 'syncing' if (hub.onHub is truthy) else ('pending_guardian' if ((hub.pendingFollow is truthy) and (hub.ward is truthy)) else ('checking' if (hub.checking is truthy) else 'idle')) %}"
        "{% set _initCopy = _hubStrings.states[_initState] %}"
    ),
    '#7b0e3d75721e': "{{ _hubStrings|stringify }}",
    '#7fbb3b962801': "{{ (hub.handle|js_or(''))|encodeURIComponent }}",
}

