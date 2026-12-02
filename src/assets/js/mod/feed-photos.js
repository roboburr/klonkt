// De Krant zelf blijft staan wanneer een filter alleen de berichten vervangt.
const wired = new WeakSet();

export function init() {
  const feed = document.getElementById('krant');
  const dialog = document.getElementById('fd-lightbox');
  if (!feed || !dialog?.showModal || wired.has(dialog)) return;
  wired.add(dialog);

  const image = dialog.querySelector('img');
  const count = dialog.querySelector('.fd-photo-count');
  const buttons = dialog.querySelectorAll('[data-step]');
  let photos = [];
  let current = 0;
  let opener;

  function show(index) {
    current = (index + photos.length) % photos.length;
    const link = photos[current];
    image.alt = link.querySelector('img')?.alt || '';
    image.src = link.href;
    count.textContent = (current + 1) + ' / ' + photos.length;
    count.hidden = photos.length === 1;
    for (const button of buttons) button.hidden = count.hidden;
  }

  feed.addEventListener('click', (event) => {
    const link = event.target.closest('a.tl-media-img, a.tl-quote-media');
    if (!link || event.defaultPrevented) return;
    if (link.closest('.nsfw-media:not(.is-shown)')) {
      event.preventDefault();
      return;
    }
    if (event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
    event.preventDefault();
    opener = link;
    const gallery = link.closest('.tl-media');
    photos = gallery ? Array.from(gallery.querySelectorAll('a.tl-media-img')) : [link];
    show(photos.indexOf(link));
    dialog.showModal();
  });

  for (const button of buttons) {
    button.addEventListener('click', () => show(current + Number(button.dataset.step)));
  }
  dialog.addEventListener('keydown', (event) => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    if (photos.length > 1) show(current + (event.key === 'ArrowLeft' ? -1 : 1));
  });
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog) dialog.close();
  });
  image.addEventListener('error', () => {
    // Sommige servers weigeren het origineel. De reeds getoonde miniatuur is dan beschikbaar.
    const preview = photos[current]?.querySelector('img')?.currentSrc;
    if (preview && image.src !== preview) image.src = preview;
  });
  dialog.addEventListener('close', () => {
    image.removeAttribute('src');
    photos = [];
    if (opener?.isConnected) opener.focus({ preventScroll: true });
    opener = null;
  });
}
