MAP = {
    '#89b3f743fb62': "{{ t('del.closing_title') if (closing is truthy) else t('del.title') }}",
    '#2b4f2c8c3c56': "{{ t('del.lead', {'host': host, 'days': days|String}) }}",
    '#5955ddae5894': "{{ t('del.what_later', {'days': days|String}) }}",
    '#36d3342706fb': "{{ t('del.move_lead', {'handle': handle}) }}",
    '#902413fc7f8a': "{{ t('del.wards', {'wards': wards|join(', ')}) }}",
    '#bf4162854740': "{{ t('del.button', {'handle': handle}) }}",
    '#148c31c38d1d': "{{ t('del.mail_note', {'email': email}) if (email is truthy) else t('del.no_mail_note') }}",
}
