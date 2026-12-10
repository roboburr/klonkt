# `if (!user) return;` bovenaan: het hele bestand alleen met een gebruiker.
RENAME = {'_isAdmin': 'psheet_isAdmin', '_canPost': 'psheet_canPost', '_roleLabel': 'psheet_roleLabel', '_base': 'psheet_base'}
MAP = {
    '#60562c05d4e5': (
        "{% if user is truthy %}"
        "{% set psheet_isAdmin = user.role == 'god' or user.role == 'admin' %}"
        "{% set psheet_canPost = (canMutate is undefined or canMutate is truthy) and permissions_canCreatePost is truthy %}"
        "{% set psheet_roleLabel = 'beheerder' if (user.role == 'god' or user.role == 'admin') else ('redacteur' if user.role == 'editor' else '') %}"
        "{% set psheet_base = siteUrlBase|js_or('') %}"
    ),
}
SUFFIX = '{% endif %}'
