MAP = {
    '#e3ef6d433aa9': "{{ papViewUrl('activity', none, reportStatus, auditCategory, none) }}",
    '#2315307bd297': "{% for account in accounts %}",
    '#5317113e6fb8': "{{ papViewUrl('activity', account.id, reportStatus, auditCategory, none) }}",
    '#040b7cf5c300': "{% if (selected is truthy) and selected.id == account.id %}",
    '#7ac9e3887a85': "{{ 'Suspended' if (account.pap_suspended_at is truthy) else ('Closing' if (account.pap_closing_at is truthy) else ('Awaiting review' if account.pap_status == 'pending' else account.pap_status)) }}",
}
