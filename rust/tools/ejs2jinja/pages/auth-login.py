RENAME = {'isPapLogin': 'login_isPap', 'hasCommunity': 'login_hasCommunity', 'showPassword': 'login_showPassword'}
MAP = {
    '#69140b5a053a': (
        "{% set login_isPap = community is defined and community is truthy %}"
        "{% set login_hasCommunity = login_isPap and (community.graphicUrl is truthy or community.description is truthy or community.rules is truthy) %}"
        "{% set login_showPassword = adminLogin is defined and adminLogin is truthy %}"
    ),
    '#62ccd5e3164b': "{{ t('auth.admin_login_title') if (login_showPassword and not login_isPap) else t('nav.login') }}",
    '#b82b75a43641': "{{ next|js_or('/account')|encodeURIComponent }}",
    '#84172e660d8b': '{% for rule in community.rules|nonEmptyLines %}',
}
