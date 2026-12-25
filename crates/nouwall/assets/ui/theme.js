// Colours of the page. Loaded before anything is drawn, so that a light window
// does not start dark. The setting is remembered here because the engine answers later.
window.nouwallTheme = (() => {
  const windowsIsLight = matchMedia('(prefers-color-scheme: light)');
  let tell = () => {};
  const read = () => { try { return localStorage.getItem('nouwall.theme'); } catch (_) { return null; } };
  function apply() {
    const set = read(), now = set === 'light' || (set === 'auto' && windowsIsLight.matches) ? 'light' : 'dark', root = document.documentElement;
    if (root.dataset.theme === now) return;
    root.dataset.theme = now;
    tell(now === 'light');
  }
  windowsIsLight.addEventListener('change', apply);
  apply();
  return {
    set(value) { if (value !== read()) { try { localStorage.setItem('nouwall.theme', value); } catch (_) { /* dark next time */ } apply(); } },
    /** `f(light)` runs whenever the colours change. */
    onChange(f) { tell = f; },
  };
})();
