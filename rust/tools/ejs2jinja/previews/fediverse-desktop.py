MAP = {
    "= t('msg.compose_placeholder') ": "{{ t('msg.chat_ph') }}",
    '#78108203cfa5': "{% set firstSection = 'berichten' if ((messageSuccess is truthy) or (messageError is truthy)) else (dashboardSection|js_or('krant')) %}{% set _hubPath = (siteUrlBase|js_or('')) ~ '/hub' %}",
    '#80a303ddef88': "{{ site.slug if (site is defined and (site is truthy) and (site.slug is truthy)) else '' }}",
}
