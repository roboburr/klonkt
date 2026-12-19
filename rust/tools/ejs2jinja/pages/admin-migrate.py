MAP = {
    '#a9938ef4cf4e': "{% set _hier = t('mig.plan_new') if (stap.isOud is truthy) else t('mig.plan_here') %}{% set _daar = t('mig.plan_here') if (stap.isOud is truthy) else t('mig.plan_old') %}",
    '#1654adb2f204': "{{ telling.tracks - (telling.audioMissing|js_or(0)) }}",
    '#f0f9bfd48676': "{% if telling.following is number %}",
    '#1e2a2a917bf0': "{{ mb(telling.bytes) }}",
    '#20437e4b19c4': "{{ t('mig.e_' ~ haalVerslag.error) if (t('mig.e_' ~ haalVerslag.error) != ('mig.e_' ~ haalVerslag.error)) else (haalVerslag.melding|js_or(haalVerslag.error)) }}",
    '#0e5b33a18a4a': "{% for w in haalVerslag.waarschuwingen[:6] %}",
    '#428f6f80134d': "{{ t('mig.state_done') if (mig.complete is truthy) else t('mig.state_busy') }}",
    '#da65a0da658b': "{{ t('mig.r_done') if (verslag.echt is truthy) else t('mig.r_dry') }}",
    '#a418768932ba': "{{ mb(verslag.bytes) }}",
    '#506133b8bb3c': "{{ t('mig.r_imported') if (verslag.echt is truthy) else t('mig.r_would') }}",
    '#402d1a52136b': "{% for w in verslag.waarschuwingen[:6] %}",
    ' if (verslag.idsBehouden === false) { ': "{% if verslag.idsBehouden == false %}",
}
