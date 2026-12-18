MAP = {
    '#7dd250a6c629': "{% for entry in auditEntries %}",
    '#75723fe2e7d9': "{% include \"partials/pap-audit-entry.html\" %}",
    '#095ff3116877': "{{ papViewUrl('audit', selected.id if selected is truthy else none, reportStatus, auditCategory, none) }}",
    '#9bf9648bd80f': "{{ papViewUrl('audit', selected.id if selected is truthy else none, reportStatus, auditCategory, auditBefore) }}",
}
