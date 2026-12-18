MAP = {
    '#4ecbb485d5a8': "{% for key, label in toolsMenu|items %}",
    '#0187722b0731': "{% with error = (error if (openAccounts is truthy) else none) %}{% include \"partials/pap-directory.html\" %}{% endwith %}",
    '#cad7dc0a5adf': "{% for key, label in [['activity', 'All activity'], ['reports', 'Flagged posts'], ['audit', 'Audit log']] %}",
    '#0e831bfbb697': "{{ papViewUrl(key, selected.id if selected is truthy else none, reportStatus, auditCategory, none) }}",
    '#a8775cd8a2c3': "{% if not (isAdmin is truthy) or (toolsMenu[tab] is truthy) %}",
    '#e0a81f341ed7': "{% for entry in entries %}",
    '#da9e710366c4': "{% include \"partials/pap-audit-entry.html\" %}",
    '#0c76f5367058': "{{ papViewUrl('activity', selected.id if selected is truthy else none, reportStatus, auditCategory, none) }}",
    '#11b7fb33805f': "{{ papViewUrl('activity', selected.id if selected is truthy else none, reportStatus, auditCategory, next) }}",
    '#94a9d511c885': "{% for key, label in [['', 'All reports'], ['pending', 'Pending'], ['reviewed', 'Reviewed']] %}",
    '#01b7e95aa393': "{% if tab == key %}",
    '#aeabfa723af3': "{% if key == reportStatus %}",
}
