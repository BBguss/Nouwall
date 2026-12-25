// Runs before the scripts of every page inside the settings window, which is the
// preview of a web wallpaper: 20 frames a second are enough there. The page still
// gets the real time. It also gets the pixel ratio of a page that is shown small, so
// that it does not draw a whole monitor for a small picture.
(() => {
  if (window === window.top) return;
  const GAP = 1000 / 20, EARLY = 8, next = window.requestAnimationFrame.bind(window), later = window.setTimeout.bind(window);
  let waiting = new Map(), running = new Map(), last = -GAP, count = 0, asked = false;
  const run = now => {
    asked = false;
    last = now;
    [running, waiting] = [waiting, new Map()];
    for (const f of running.values()) {
      try { f(now); } catch (e) { window.reportError(e); }
    }
    running.clear();
  };
  window.requestAnimationFrame = f => {
    // Let the browser complain.
    if (typeof f !== 'function') return next(f);
    waiting.set(++count, f);
    if (!asked) {
      asked = true;
      // The browser rounds up to the next picture of the screen.
      later(() => next(run), Math.max(0, last + GAP - EARLY - performance.now()));
    }
    return count;
  };
  window.cancelAnimationFrame = n => { waiting.delete(n); running.delete(n); };

  // See `start` in preview.js.
  const ratio = Number((/^nouwall-preview ([\d.]+)$/.exec(window.name) || [])[1]);
  if (ratio > 0) Object.defineProperty(window, 'devicePixelRatio', { get: () => ratio, configurable: true, enumerable: true });
})();
