MAP = {
    '#59ac3d29e810': "{% set _slug = postSlug if (postSlug is defined and (postSlug is truthy)) else '' %}{% set _base = siteUrlBase if (siteUrlBase is defined and (siteUrlBase is truthy)) else '' %}{% set _patron = patronUrl if (patronUrl is defined and (patronUrl is truthy)) else '' %}",
    '#63e5785de834': "{{ t('pres.tier_p', {'need': (((neededCents if neededCents is defined else 0) / 100)|toFixed(2)), 'have': (((haveCents if haveCents is defined else 0) / 100)|toFixed(2))}) }}",
}
