MAP = {
    '#750a053a53b3': "{{ ' selected' if defaultLang == l.code else '' }}",
    '#b0eda263cd39': "{% set _tz = ['Europe/Amsterdam','Europe/Brussels','Europe/Berlin','Europe/Paris','Europe/London','Europe/Madrid','Europe/Rome','Europe/Lisbon','Europe/Warsaw','Europe/Athens','UTC','America/New_York','America/Chicago','America/Los_Angeles','America/Sao_Paulo','Asia/Tokyo','Asia/Dubai','Australia/Sydney'] %}{% if (timezone is truthy) and (timezone not in _tz) %}{% set _tz = [timezone] + _tz %}{% endif %}",
    '#303c56bf089e': "{{ ' selected' if timezone == z else '' }}",
    '#187f01fd10e7': "{{ (premium.supportCents / 100)|toFixed(2) }}",
    '#baa9616d294d': "{{ t('aset.smtp_pass_ph_set') if ((smtp is truthy) and (smtp.passSet is truthy)) else t('aset.smtp_pass_ph') }}",
}
