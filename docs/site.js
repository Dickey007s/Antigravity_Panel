const play = document.getElementById('play-frame');
const film = document.getElementById('film-frame');
const direct = document.querySelector('.demo-link');
const buttons = [...document.querySelectorAll('[data-demo-mode]')];

for (const button of buttons) {
  button.addEventListener('click', () => {
    const watch = button.dataset.demoMode === 'film';
    if (button.getAttribute('aria-pressed') === 'true') return;
    for (const other of buttons) other.setAttribute('aria-pressed', String(other === button));
    play.hidden = watch;
    film.hidden = !watch;
    if (watch) film.src = film.dataset.src;
    else film.removeAttribute('src'); // Stop the film entirely when leaving it.
    direct.href = watch ? direct.dataset.film : direct.dataset.play;
  });
}
