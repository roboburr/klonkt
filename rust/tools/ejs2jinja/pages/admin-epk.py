MAP = {
    '#ba05552d640c': "{% set _untitled = t('aepk.untitled') %}",
    '#cf91bb842065': "{{ 'checked' if (t.id in chosenTracks) else '' }}",
    '#4f8ccf25b7ef': "{{ t.title|js_or(_untitled) }}",
}
