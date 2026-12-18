MAP = {
    '#b19e9edc91b4': "{% set ss = shows if shows is defined else [] %}{% set msg = msg if msg is defined else '' %}{% set smtp = smtp if smtp is defined else false %}{% set nc = notifyCount if notifyCount is defined else 0 %}",
    '#2b2fbdf58d96': "{% set agOn = (agendaEnabled is defined and (agendaEnabled is truthy)) %}",
    '#31a0dd71f23a': "{{ '' if (smtp is truthy) else (' ' ~ t('ashow.smtp_required')) }}",
    '#478f487f288c': "{% set _delConfirm = t('ashow.del_confirm') %}",
}
