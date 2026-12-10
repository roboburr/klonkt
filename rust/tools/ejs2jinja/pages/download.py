# download.ejs: het formulier voor één nummer, en de download zelf.
RENAME = {'_ready_h1': 'dl_ready_h1', '_ready_sub': 'dl_ready_sub', '_manual': 'dl_manual',
          '_capture_sub': 'dl_capture_sub', '_email_ph': 'dl_email_ph', '_download_btn': 'dl_download_btn',
          'tr': 'dl_tr', 'st': 'dl_st', 'fileUrl': 'dl_fileUrl'}
MAP = {
    '#92e593326cec': ("{% set dl_ready_h1 = t('dl.ready_title') %}{% set dl_ready_sub = t('dl.ready_sub') %}"
                      "{% set dl_manual = t('dl.manual') %}{% set dl_capture_sub = t('dl.capture_sub') %}"
                      "{% set dl_email_ph = t('dl.email_ph') %}{% set dl_download_btn = t('dl.download_btn') %}"),
    '#11fa861a0c60': ("{% set dl_tr = dlTrack if dlTrack is defined else {} %}"
                      "{% set dl_st = dlState if dlState is defined else 'form' %}"
                      "{% set dl_fileUrl = (siteUrlBase|String) ~ '/download/' ~ (dl_tr.id|String) ~ '/bestand' %}"),
    '#1f37ec02ce9e': "{% with pageData = {'fileUrl': dl_fileUrl} %}{% include \"partials/page-data.html\" %}{% endwith %}",
}
