MAP = {
    '#de7ab86d9d8a': "{% if (canMutate is truthy) %}{% set canUnfollow = (person.following is truthy) and person.status != 'pending' and ((dashboard is defined and (dashboard is truthy)) or not (person.unreachable is truthy)) %}{% set canRemove = (person.follower_id is truthy) and ((dashboard is defined and (dashboard is truthy)) or (person.unreachable is truthy)) %}",
    '#59f7cad032d8': "{{ (connectPrefix|js_or('')) ~ '/news/autoboost' ~ (connectSuffix|js_or('')) }}",
    '#d6f797bcee10': "{{ (connectPrefix|js_or('')) ~ '/news/unfollow' ~ (connectSuffix|js_or('')) }}",
    '#57f56ae40fdb': "{{ (connectPrefix|js_or('')) ~ '/followers/' ~ person.follower_id ~ '/remove' ~ (connectSuffix|js_or('')) }}",
}

