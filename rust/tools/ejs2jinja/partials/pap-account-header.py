MAP = {
    '#98f208d97d66': "{{ ogOrigin|urlHost }}",
    '#b288fabb9fe5': "{{ 'Administrator' if account.role == 'god' else ('Post moderator' if (account.pap_moderator is truthy) else 'Member') }}",
    '#8bc20b99d663': "{{ 'Suspended' if (account.pap_suspended_at is truthy) else ('Closing' if (account.pap_closing_at is truthy) else account.pap_status) }}",
    '#b41013a0c032': "{{ 0 if (account.pap_moderator is truthy) else 1 }}",
}
