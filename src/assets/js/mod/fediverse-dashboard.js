const desktop = matchMedia('(min-width: 1000px)');
const storageKey = 'klonkt.fediverse.columns';
const wired = new WeakSet();
let refreshWidths;

function storedWidths() {
  try {
    const value = JSON.parse(localStorage.getItem(storageKey));
    if (value && ['left', 'right'].every(side => Number.isFinite(value[side]) && value[side] > 0 && value[side] < 1)) return value;
  } catch { /* De standaardbreedtes werken ook zonder opslag. */ }
  return null;
}

function wireColumns(layout) {
  const columns = { left: layout.querySelector('#connect'), right: layout.querySelector('#berichten') };
  const dividers = layout.querySelectorAll('[data-fd-divider]');
  let preferences = storedWidths();
  let drag = null;
  const widths = () => Object.fromEntries(Object.entries(columns).map(([side, el]) => [side, el.getBoundingClientRect().width]));
  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

  function space() {
    const css = getComputedStyle(layout);
    const number = name => parseFloat(css.getPropertyValue('--fd-' + name));
    return {
      total: layout.clientWidth - 2 * number('divider-size'),
      left: number('left-min'),
      right: number('right-min'),
      center: number('center-min'),
    };
  }

  function fit() {
    if (!layout.isConnected || !desktop.matches || drag) return;
    const { total, left, right, center } = space();
    if (preferences) {
      const desiredLeft = Math.max(left, preferences.left * total);
      const desiredRight = Math.max(right, preferences.right * total);
      const required = desiredLeft - left + desiredRight - right;
      const share = required ? Math.min(1, (total - left - right - center) / required) : 1;
      layout.style.setProperty('--fd-left', left + (desiredLeft - left) * share + 'px');
      layout.style.setProperty('--fd-right', right + (desiredRight - right) * share + 'px');
    }
    updateLabels();
  }

  function bounds(side) {
    const limits = space();
    const other = side === 'left' ? 'right' : 'left';
    const current = widths();
    return [limits[side], Math.max(limits[side], limits.total - limits.center - current[other])];
  }

  function updateLabels() {
    const current = widths();
    for (const handle of dividers) {
      const side = handle.dataset.fdDivider;
      const [min, max] = bounds(side);
      for (const [name, value] of Object.entries({ min, max, now: current[side] })) {
        handle.setAttribute('aria-value' + name, Math.round(value));
      }
    }
  }

  function apply(side, value) {
    const [min, max] = bounds(side);
    const other = side === 'left' ? 'right' : 'left';
    layout.style.setProperty('--fd-' + other, widths()[other] + 'px');
    layout.style.setProperty('--fd-' + side, clamp(value, min, max) + 'px');
    updateLabels();
  }

  function save() {
    const { total } = space();
    const { left, right } = widths();
    preferences = { left: left / total, right: right / total };
    try { localStorage.setItem(storageKey, JSON.stringify(preferences)); } catch { /* Geen opslagtoegang. */ }
  }

  for (const handle of dividers) {
    const side = handle.dataset.fdDivider;
    const direction = side === 'left' ? 1 : -1;
    handle.addEventListener('pointerdown', event => {
      if (!desktop.matches || drag || event.button !== 0) return;
      drag = { id: event.pointerId, x: event.clientX, start: widths()[side] };
      handle.setPointerCapture(event.pointerId);
      layout.classList.add('is-resizing');
      handle.classList.add('is-dragging');
    });
    handle.addEventListener('pointermove', event => {
      if (drag?.id === event.pointerId && handle.hasPointerCapture(event.pointerId)) {
        apply(side, drag.start + (event.clientX - drag.x) * direction);
      }
    });
    function finish(event, persist) {
      if (drag?.id !== event.pointerId || !handle.classList.contains('is-dragging')) return;
      drag = null;
      layout.classList.remove('is-resizing');
      handle.classList.remove('is-dragging');
      if (persist && desktop.matches) save();
      else if (!preferences) {
        layout.style.removeProperty('--fd-left');
        layout.style.removeProperty('--fd-right');
      }
      fit();
    }
    handle.addEventListener('pointerup', event => finish(event, true));
    handle.addEventListener('lostpointercapture', event => finish(event, false));
    handle.addEventListener('keydown', event => {
      if (!desktop.matches || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const [min, max] = bounds(side);
      const delta = (event.key === 'ArrowLeft' ? -1 : 1) * direction * (event.shiftKey ? 40 : 16);
      apply(side, event.key === 'Home' ? min : event.key === 'End' ? max : widths()[side] + delta);
      save();
    });
  }
  fit();
  refreshWidths = fit;
}

export function init() {
  const layout = document.querySelector('.fd-layout');
  if (!layout || wired.has(layout)) return;
  wired.add(layout);
  wireColumns(layout);
}

window.addEventListener('resize', () => refreshWidths?.());
document.addEventListener('pcmsNav', () => {
  if (!document.querySelector('.fd-layout')) refreshWidths = null;
});
