// Antigravity Panel homepage: nav shading on scroll, scroll reveals, and the demo tabs.
// Shared by / and /en/; every language-specific string and URL lives in the HTML.
(() => {
  'use strict';

  // The nav gets its frosted bar once the page moves.
  const nav = document.querySelector('.nav');
  const shade = () => nav.classList.toggle('scrolled', scrollY > 8);
  addEventListener('scroll', shade, { passive: true });
  shade();

  // Reveal blocks as they enter the viewport (skipped when motion is reduced).
  const items = document.querySelectorAll('.rv');
  if (!('IntersectionObserver' in window) || matchMedia('(prefers-reduced-motion: reduce)').matches) {
    items.forEach((el) => el.classList.add('in'));
  } else {
    document.documentElement.classList.add('has-reveals');
    const io = new IntersectionObserver((entries) => {
      for (const e of entries) if (e.isIntersecting) { e.target.classList.add('in'); io.unobserve(e.target); }
    }, { rootMargin: '0px 0px -8% 0px', threshold: 0.12 });
    items.forEach((el) => io.observe(el));
  }

  // Keep the playground state, but unload the film when leaving it to stop playback.
  const tabs = [...document.querySelectorAll('[role=tab]')];
  const open = document.querySelector('[data-open]');
  function select(tab, focus) {
    for (const t of tabs) {
      const on = t === tab;
      t.setAttribute('aria-selected', on);
      t.tabIndex = on ? 0 : -1;
      const panel = document.getElementById(t.getAttribute('aria-controls'));
      panel.hidden = !on;
      if (!on && panel.id === 'film') panel.removeAttribute('src');
      if (on && !panel.getAttribute('src')) panel.setAttribute('src', panel.dataset.src);
      if (on) panel.parentElement.dataset.selected = panel.id;
      if (on && open) open.href = panel.dataset.src;
    }
    if (focus) tab.focus();
  }
  tabs.forEach((t, i) => {
    t.addEventListener('click', () => select(t));
    t.addEventListener('keydown', (e) => {
      if (e.key === 'Home' || e.key === 'End') {
        e.preventDefault();
        select(e.key === 'Home' ? tabs[0] : tabs.at(-1), true);
        return;
      }
      const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
      if (d) { e.preventDefault(); select(tabs[(i + d + tabs.length) % tabs.length], true); }
    });
  });
  if (tabs.length) select(tabs[0]);
})();
