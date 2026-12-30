// Custom scrollbars. Native bars are hidden in app.css; every [data-scroll]
// element (and the page itself) gets an overlay thumb here. Wheel, touch and
// keyboard scrolling stay native.
const MIN_THUMB = 32, THICK = 10;
const bars = new Map(); // element -> { x, y }
let queued = false;

const schedule = () => {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => { queued = false; update(); });
};
const resized = new ResizeObserver(schedule);

function bar(target, axis) {
  const track = document.createElement('div'), thumb = document.createElement('div');
  track.className = `sb sb-${axis}`;
  track.setAttribute('aria-hidden', 'true');
  track.hidden = true;
  track.append(thumb);
  const [pos, size, client, scroll] = axis === 'y'
    ? ['clientY', 'height', 'clientHeight', 'scrollTop']
    : ['clientX', 'width', 'clientWidth', 'scrollLeft'];
  const total = axis === 'y' ? 'scrollHeight' : 'scrollWidth';
  track.onpointerdown = down => {
    down.preventDefault();
    const box = thumb.getBoundingClientRect();
    if (down.target !== thumb) { // click on the track: one page towards the pointer
      target[scroll] += target[client] * (down[pos] < (axis === 'y' ? box.top : box.left) ? -0.9 : 0.9);
      return;
    }
    const start = down[pos], from = target[scroll];
    const ratio = (target[total] - target[client]) / Math.max(1, track.getBoundingClientRect()[size] - box[size]);
    thumb.setPointerCapture(down.pointerId);
    track.classList.add('drag');
    thumb.onpointermove = move => target[scroll] = from + (move[pos] - start) * ratio;
    thumb.onlostpointercapture = () => { thumb.onpointermove = null; track.classList.remove('drag'); };
  };
  // wheel over the bar scrolls its area
  track.onwheel = e => { e.preventDefault(); target.scrollBy(e.deltaX, e.deltaY); };
  return track;
}

const place = (track, style) => { for (const [k, v] of Object.entries(style)) if (track.style[k] !== v) track.style[k] = v; };

/** The area left visible by the scrolling ancestors of `element`, if any. */
function clipOf(element) {
  let box = null;
  for (let p = element.parentElement?.closest('[data-scroll]'); p; p = p.parentElement?.closest('[data-scroll]')) {
    const r = p.getBoundingClientRect();
    box = box
      ? { left: Math.max(box.left, r.left), top: Math.max(box.top, r.top), right: Math.min(box.right, r.right), bottom: Math.min(box.bottom, r.bottom) }
      : { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
  }
  return box;
}

function measure(target, { x, y }) {
  const root = target === document.scrollingElement;
  const host = (!root && target.closest('dialog')) || document.body; // modal dialogs are on the top layer
  for (const track of [x, y]) if (track.parentNode !== host) host.append(track);
  const visible = root || (target.getClientRects().length > 0 && getComputedStyle(target).visibility !== 'hidden');
  const rect = root ? { left: 0, top: 0, width: innerWidth, height: innerHeight } : target.getBoundingClientRect();
  const clip = root ? null : clipOf(target);
  for (const [axis, track] of [['x', x], ['y', y]]) {
    const vertical = axis === 'y';
    const client = vertical ? target.clientHeight : target.clientWidth;
    const total = vertical ? target.scrollHeight : target.scrollWidth;
    const overflow = getComputedStyle(target)[vertical ? 'overflowY' : 'overflowX'];
    // the edge the bar sits on must be inside every scrolling parent
    const edge = vertical ? rect.left + rect.width : rect.top + rect.height;
    const clipped = clip && (vertical ? edge > clip.right + 1 || edge < clip.left : edge > clip.bottom + 1 || edge < clip.top);
    const need = visible && !clipped && total > client + 1 && (root ? overflow !== 'hidden' : /auto|scroll/.test(overflow));
    if (track.hidden === need) track.hidden = !need;
    if (!need) continue;
    let from = vertical ? rect.top : rect.left, to = from + (vertical ? rect.height : rect.width);
    if (clip) {
      from = Math.max(from, vertical ? clip.top : clip.left);
      to = Math.min(to, vertical ? clip.bottom : clip.right);
    }
    const length = Math.max(0, to - from);
    const thumb = Math.min(length, Math.max(MIN_THUMB, length * client / total));
    const offset = (length - thumb) * (vertical ? target.scrollTop : target.scrollLeft) / (total - client);
    place(track, vertical
      ? { left: `${edge - THICK}px`, top: `${from}px`, height: `${length}px` }
      : { left: `${from}px`, top: `${edge - THICK}px`, width: `${length}px` });
    place(track.firstChild, vertical
      ? { height: `${thumb}px`, transform: `translateY(${offset}px)` }
      : { width: `${thumb}px`, transform: `translateX(${offset}px)` });
  }
}

function update() {
  const wanted = new Set([document.scrollingElement, ...document.querySelectorAll('[data-scroll]')]);
  for (const [target, pair] of bars) if (!wanted.has(target)) {
    pair.x.remove(); pair.y.remove(); resized.unobserve(target); bars.delete(target);
  }
  for (const target of wanted) {
    if (!bars.has(target)) { bars.set(target, { x: bar(target, 'x'), y: bar(target, 'y') }); resized.observe(target); }
    measure(target, bars.get(target));
  }
}

export function scrollbars() {
  addEventListener('scroll', schedule, { capture: true, passive: true });
  addEventListener('resize', schedule);
  document.addEventListener('toggle', schedule, true); // <details> and <dialog>
  new MutationObserver(changes => {
    if (changes.some(c => !c.target.closest?.('.sb, .monaco-editor'))) schedule();
  }).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  schedule();
}
