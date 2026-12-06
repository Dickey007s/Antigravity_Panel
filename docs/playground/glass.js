// The panel and toast share the same optical filter. Each needs a displacement
// map at its own size so the bevel follows its outline instead of stretching.
const mapCache = new Map();
const MAX_MAPS = 8;

function displacementMap(w, h, radius) {
  const key = `${w}x${h}:${radius}`;
  const cached = mapCache.get(key);
  if (cached) return cached;

  const canvas = Object.assign(document.createElement('canvas'), { width: w, height: h });
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  const img = ctx.createImageData(w, h);
  // Neutral displacement in the center; only calculate refraction at the bezel.
  new Uint32Array(img.data.buffer).fill(0xff808080);
  const cx = w / 2 - 0.5;
  const cy = h / 2 - 0.5;
  const hx = w / 2 - radius;
  const hy = h / 2 - radius;
  for (let y = 0; y < h; y++) {
    const ry = y - cy;
    const ay = Math.abs(ry) - hy;
    for (let x = 0; x < w; x++) {
      const rx = x - cx;
      const ax = Math.abs(rx) - hx;
      if (ax <= 0 && ay <= 0) continue;
      let depth, nx = 0, ny = 0;
      if (ax > 0 && ay > 0) {
        const len = Math.hypot(ax, ay);
        depth = radius - len;
        nx = Math.sign(rx) * ax / len;
        ny = Math.sign(ry) * ay / len;
      } else if (ax > ay) {
        depth = radius - ax;
        nx = Math.sign(rx);
      } else {
        depth = radius - ay;
        ny = Math.sign(ry);
      }
      if (depth <= -2 || depth >= radius) continue;
      const power = 126 * (1 - Math.max(0, depth) / radius) ** 2.1;
      const pixel = (y * w + x) * 4;
      img.data[pixel] = Math.round(128 - nx * power);
      img.data[pixel + 1] = Math.round(128 - ny * power);
    }
  }
  ctx.putImageData(img, 0, 0);
  const url = canvas.toDataURL('image/png');
  if (mapCache.size >= MAX_MAPS) mapCache.delete(mapCache.keys().next().value);
  mapCache.set(key, url);
  return url;
}

function mountSurface(element, filter, radius) {
  element.prepend(document.getElementById('glassLayers').content.cloneNode(true));
  const image = element.querySelector('.liquid-backdrop-img');
  const map = filter.querySelector('feImage');
  let lastSize = '';

  function syncBounds() {
    const w = element.offsetWidth;
    const h = element.offsetHeight;
    const size = `${w}x${h}`;
    if (!w || !h || size === lastSize) return;
    const url = displacementMap(w, h, Math.min(radius, w / 2, h / 2));
    if (!url) return;
    lastSize = size;
    map.setAttribute('width', w);
    map.setAttribute('height', h);
    map.setAttribute('href', url);
  }

  return { element, image, syncBounds };
}

export function createGlass(panel, toast) {
  const mainFilter = document.getElementById('apple-liquid-glass');
  const toastFilter = mainFilter.cloneNode(true);
  toastFilter.id = 'toast-liquid-glass';
  for (const channel of toastFilter.querySelectorAll('feDisplacementMap')) {
    channel.setAttribute('scale', Number(channel.getAttribute('scale')) / 2);
  }
  mainFilter.after(toastFilter);

  const main = mountSurface(panel, mainFilter, 28);
  const notice = mountSurface(toast, toastFilter, 14);
  let frame = null;

  function updateImage(surface, capture) {
    const scale = capture.scale_factor || window.devicePixelRatio || 1;
    const height = `${capture.phys_height / scale}px`;
    if (surface.image.style.height !== height) surface.image.style.height = height;
    if (surface.image.getAttribute('src') !== capture.data_url) surface.image.src = capture.data_url;
  }

  function syncToast() {
    notice.syncBounds();
    if (toast.hidden) return;
    if (frame?.includes_toast) {
      // Same native capture as the main panel, with the toast's own screen offset.
      notice.image.style.left = `${-toast.offsetLeft}px`;
      notice.image.style.top = `${-toast.offsetTop}px`;
      updateImage(notice, frame);
    } else {
      notice.image.removeAttribute('src');
    }
  }

  if (window.ResizeObserver) {
    const observer = new ResizeObserver((entries) => {
      for (const { target } of entries) {
        if (target === main.element) main.syncBounds();
        else syncToast();
      }
    });
    observer.observe(panel);
    observer.observe(toast);
  }
  main.syncBounds();

  return {
    get revision() { return frame?.revision ?? 0; },
    apply(capture) {
      if (!capture?.data_url || capture.revision <= (frame?.revision ?? 0)) return;
      frame = capture;
      updateImage(main, capture);
      syncToast();
    },
    syncToast,
  };
}
