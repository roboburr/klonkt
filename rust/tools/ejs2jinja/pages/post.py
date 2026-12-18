# post.ejs: de pagina van één bericht. Wat de view via `permissions.*` vroeg,
# rekent render.rs uit (`permissions_canEditPost`, `permissions_canDeletePost`).
RENAME = {'_base': 'post_base', '_fedi': 'post_fedi', '_shareAbsUrl': 'post_shareAbsUrl', '_lead': 'post_lead'}
NODE = ("{% with n = n, canManageSite = (canManageSite if canManageSite is defined else false), _base = post_base,"
        " siteAvatar = (siteAvatar if siteAvatar is defined else none), postSlug = post.slug, reAssets = false %}"
        "{% include \"partials/fedi-node.html\" %}{% endwith %}")
MAP = {
    '#ef02eabed7dd': "{% set post_base = siteUrlBase|js_or('') %}",
    "= post.content_warning || t('post.nsfw_warning') ": "{{ post.content_warning|js_or(t('post.nsfw_warning')) }}",
    '= post.published_at || post.created_at ': '{{ post.published_at|js_or(post.created_at) }}',
    '= formatDate(post.published_at || post.created_at) ': '{{ formatDate(post.published_at|js_or(post.created_at)) }}',
    '#63719648ddb6': ("{% for o in poll.options %}"
                      "{% set post_lead = poll.total > 0 and o.count == (poll.options|map(attribute='count')|max) %}"),
    "= poll.voters === 1 ? t('poll.voter_one') : t('poll.voter_many') ":
        "{{ t('poll.voter_one') if poll.voters == 1 else t('poll.voter_many') }}",
    '= new Date(poll.endTime).toLocaleString() ': '{{ poll.endTime|toLocaleString }}',
    " var _shareAbsUrl = (typeof ogOrigin !== 'undefined' && ogOrigin ? ogOrigin : '') + (typeof _base !== 'undefined' && _base ? _base : '') + '/' + post.slug; ":
        "{% set post_shareAbsUrl = (ogOrigin|js_or('') if ogOrigin is defined else '') ~ post_base ~ '/' ~ (post.slug|String) %}",
    ' if (user && (permissions.canEditPost(user, post, site) || permissions.canDeletePost(user, post, site))) { ':
        '{% if (user is truthy) and ((permissions_canEditPost is truthy) or (permissions_canDeletePost is truthy)) %}',
    ' if (permissions.canEditPost(user, post, site)) { ': '{% if permissions_canEditPost is truthy %}',
    ' if (permissions.canDeletePost(user, post, site)) { ': '{% if permissions_canDeletePost is truthy %}',
    " var _fedi = (typeof fediverse !== 'undefined' && fediverse) ? fediverse : { thread: [], likeCount: 0, announceCount: 0 }; ":
        "{% set post_fedi = fediverse if fediverse is defined and (fediverse is truthy) else {'thread': [], 'likeCount': 0, 'announceCount': 0} %}",
    '= (_fedi.thread || []).length ': '{{ post_fedi.thread|js_or([])|length }}',
    '#20e4791115ff': NODE,
    '#4dced80bb280': "{{ rp.external_url|js_or((rp._urlBase|js_or('')) ~ '/' ~ (rp.slug|String)) }}",
    '#e30c6e9dae2b': '{{ thumb(rp.cover_image_url, 480) if (rp.external_url is truthy) else rp.cover_image_url }}',
    '#1d1a06520b60': "{{ [formatDate(rp.published_at) if (rp.published_at is truthy) else none, rp.source_name]|select('truthy')|join(' · ') }}",
    '#94874ebbfeaa': "{{ rp.title|js_or(('🔒 ' ~ t('fgate.title')) if ((rp.fan_only is truthy) or rp.ap_visibility == 'friends') else '') }}",
}
