# chrome.ejs: welke kop een pagina krijgt.
RENAME = {
    '_isAdmin': 'chrome_isAdmin', '_isAuth': 'chrome_isAuth', '_isChat': 'chrome_isChat',
    'hubLanding': 'chrome_hubLanding', '_featurePage': 'chrome_featurePage', '_headerless': 'chrome_headerless',
}
MAP = {
    '#917c921291bf': (
        "{% set chrome_isAdmin = bodyClass is string and 'on-admin' in bodyClass %}"
        "{% set chrome_isAuth = bodyClass is string and 'on-auth' in bodyClass and not (papChrome is truthy) %}"
        "{% set chrome_isChat = bodyClass is string and 'on-chat' in bodyClass %}"
        "{% set chrome_hubLanding = bodyClass is string and 'on-hub' in bodyClass %}"
        "{% set chrome_featurePage = bodyClass is string and 'on-downloads' not in bodyClass and ('on-epk' in bodyClass"
        " or 'on-download' in bodyClass or 'on-linkbio' in bodyClass or 'on-newsletter' in bodyClass or 'on-special' in bodyClass) %}"
        "{% set chrome_headerless = chrome_hubLanding or chrome_isChat or chrome_featurePage %}"
    ),
}
