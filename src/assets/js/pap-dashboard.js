const menu = document.querySelector('.pap-tools');
if (menu) {
  document.addEventListener('click', event => {
    if (menu.open && !menu.contains(event.target)) menu.open = false;
  });
  menu.addEventListener('keydown', event => {
    if (menu.open && event.key === 'Escape') {
      menu.open = false;
      menu.querySelector('summary').focus();
    }
  });
}

// Het mobiele dialoogvenster gebruikt dezelfde accountlijst en formulieren als de desktopkolom.
const drawer = document.getElementById('pap-account-drawer');
const accounts = document.getElementById('pap-accounts');
const toggle = document.querySelector('.pap-directory-toggle');
if (drawer?.showModal && accounts && toggle) {
  const slot = accounts.parentElement;
  const mobile = matchMedia('(max-width: 48rem)');
  document.body.classList.add('pap-drawer-ready');
  toggle.setAttribute('aria-haspopup', 'dialog');
  toggle.setAttribute('aria-controls', drawer.id);

  function openDrawer() {
    drawer.append(accounts);
    drawer.showModal();
  }
  toggle.addEventListener('click', event => {
    event.preventDefault();
    openDrawer();
  });
  drawer.addEventListener('close', () => {
    slot.append(accounts);
    if (mobile.matches) toggle.focus({ preventScroll: true });
  });
  drawer.addEventListener('click', event => {
    if (event.target !== drawer) return;
    const rect = drawer.getBoundingClientRect();
    if (event.clientX > rect.right || event.clientX < rect.left) drawer.close();
  });
  mobile.addEventListener('change', () => {
    if (!mobile.matches && drawer.open) drawer.close();
  });
  if (mobile.matches && drawer.dataset.open === 'yes') openDrawer();
}
