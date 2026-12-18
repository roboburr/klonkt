MAP = {
    '#c97df02f44b0': "{% set _u_self = t('ausr.you') %}{% set _u_t_sites = t('ausr.t_sites') %}{% set _u_t_posts = t('ausr.t_posts') %}{% set _u_t_joined = t('ausr.t_joined') %}{% set _u_l_sites = t('ausr.l_sites') %}{% set _u_l_posts = t('ausr.l_posts') %}{% set _u_l_joined = t('ausr.l_joined') %}{% set _u_newklonkt = t('ausr.new_klonkt') %}{% set _u_rol = t('ausr.role_label') %}{% set _u_r_kijker = t('ausr.role_kijker') %}{% set _u_r_member = t('ausr.role_member') %}{% set _u_r_admin = t('ausr.role_admin') %}{% set _u_r_god = t('ausr.role_god') %}{% set _u_del = t('ausr.delete') %}",
    '#90bbc616fcbe': "{{ (' is-self' if u.id == user.id else '') }}",
    '#4d5a3517a9cf': "{% if u.id == user.id %}",
    '#02eb04d92976': "{% if u.id == user.id or not (canMutate is truthy) %}",
    '#b174fc96df75': "{% if u.id != user.id and (canMutate is truthy) %}",
    '#2e421455238b': "{% set _warn = (t('ausr.del_warn', {'n': u.post_count}) ~ ' ') if (u.post_count + u.site_count) > 0 else '' %}",
}
