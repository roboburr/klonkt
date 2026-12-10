MAP = {
    '#16e9221ae890': '{{ currentYear() }}',
    '#2329c542aa82': "{{ 'Klonkt-PAP' if (papChrome is truthy or papManagement is truthy) else ((site.title if site is truthy else none)|js_or('Klonkt')) }}",
    '#8f54e36ece3e': '{% if appVersion is truthy %} v{{ appVersion }}{% endif %}',
}
