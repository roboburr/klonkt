MAP = {
    '#777337ad4bb5': "{% set _mv = movedTo if (movedTo is defined and (movedTo is truthy)) else none %}",
    '#0a4e93704f81': "{% set _tlBase = siteUrlBase if (siteUrlBase is defined and (siteUrlBase is truthy)) else '' %}",
    '#89acea8792c3': "{{ t('fedi.unlike_short') if (liked is truthy) else t('fedi.likes') }}",
    '#8a1f9fce62ec': "{{ t('tl.unboost') if (boosted is truthy) else t('fedi.boosts') }}",
    '#98649c8ef8bb': "{% with replyUri = note, replyDisabled = (_mv is truthy), replyClass = 'tl-act tl-act-reply', showReplyLabel = false %}{% include \"partials/post-reply-button.html\" %}{% endwith %}",
}

