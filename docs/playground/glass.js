// Shared zero-WebGL SVG Liquid Glass optical engine for the panel and toast.
// Generates a true Snell's Law convex meniscus displacement map per surface size
// so text & UI behind the curved rim bend sharply with vivid RGB prism dispersion.

const mapCache = new Map();
const MAX_MAPS = 8;
const GLASS_IOR = 1.52;

function displacementMap(w, h, cornerRadius, bevelWidth) {
  const key = `${w}x${h}:${cornerRadius}:${bevelWidth}`;
  const cached = mapCache.get(key);
  if (cached) return cached;

  const canvas = Object.assign(document.createElement('canvas'), { width: w, height: h });
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  const img = ctx.createImageData(w, h);
  // Neutral displacement (128, 128) in the flat core; bend light only across the curved meniscus.
  new Uint32Array(img.data.buffer).fill(0xff808080);

  const cx = w / 2 - 0.5;
  const cy = h / 2 - 0.5;
  const hx = w / 2 - cornerRadius;
  const hy = h / 2 - cornerRadius;

  for (let y = 0; y < h; y++) {
    const ry = y - cy;
    const ay = Math.abs(ry) - hy;
    for (let x = 0; x < w; x++) {
      const rx = x - cx;
      const ax = Math.abs(rx) - hx;

      // Exact rounded-rectangle SDF distance inward from the border.
      let depth, nx = 0, ny = 0;
      if (ax > 0 && ay > 0) {
        const len = Math.hypot(ax, ay);
        depth = cornerRadius - len;
        nx = Math.sign(rx) * ax / len;
        ny = Math.sign(ry) * ay / len;
      } else if (ax > ay) {
        depth = cornerRadius - ax;
        nx = Math.sign(rx);
      } else {
        depth = cornerRadius - ay;
        ny = Math.sign(ry);
      }

      if (depth <= -2 || depth >= bevelWidth) continue;

      // Snell's Law convex glass meniscus: flat toward the core, steep optical bend near the lip.
      const u = 1 - Math.max(0, depth) / bevelWidth;
      const sinTheta = Math.min(0.955, u * u * 0.955);
      const thetaI = Math.asin(sinTheta);
      const thetaT = Math.asin(sinTheta / GLASS_IOR);
      const deflection = Math.min(1, Math.tan(thetaI - thetaT) / 0.82);
      const power = 127 * deflection;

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

function smoothstep(edge0, edge1, x) {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

function mountSurface(element, filter, cornerRadius, bevelWidth) {
  element.prepend(document.getElementById('glassLayers').content.cloneNode(true));
  const image = element.querySelector('.liquid-backdrop-img');
  const map = filter.querySelector('feImage');
  let lastSize = '';

  function syncBounds() {
    const w = element.offsetWidth;
    const h = element.offsetHeight;
    const size = `${w}x${h}`;
    if (!w || !h || size === lastSize) return;
    const r = Math.min(cornerRadius, w / 2, h / 2);
    const b = Math.min(bevelWidth, w / 2, h / 2);
    const url = displacementMap(w, h, r, b);
    if (!url) return;
    lastSize = size;
    map.setAttribute('width', w);
    map.setAttribute('height', h);
    map.setAttribute('href', url);
  }

  return { element, image, syncBounds };
}

export function createGlass(panel, toast) {
  const stage = panel.parentElement || document.documentElement;
  const mainFilter = document.getElementById('apple-liquid-glass');
  const toastFilter = mainFilter.cloneNode(true);
  toastFilter.id = 'toast-liquid-glass';
  for (const channel of toastFilter.querySelectorAll('feDisplacementMap')) {
    channel.setAttribute('scale', Math.round(Number(channel.getAttribute('scale')) * 0.48));
  }
  mainFilter.after(toastFilter);

  const main = mountSurface(panel, mainFilter, 28, 14);
  const notice = mountSurface(toast, toastFilter, 14, 8);
  let frame = null;

  function applyLight(capture) {
    const luma = typeof capture.edge_luma === 'number' ? capture.edge_luma : 0;
    const light = smoothstep(0.60, 0.92, luma);
    stage.style.setProperty('--glass-light', light.toFixed(3));
  }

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
  stage.style.setProperty('--glass-light', '0');

  return {
    get revision() { return frame?.revision ?? 0; },
    apply(capture) {
      if (!capture?.data_url || capture.revision <= (frame?.revision ?? 0)) return;
      frame = capture;
      applyLight(capture);
      updateImage(main, capture);
      syncToast();
    },
    syncToast,
  };
}
