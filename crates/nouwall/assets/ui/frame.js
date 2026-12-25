// Runs before the page of a web wallpaper in the preview, and before the pages inside
// it. They get at most 30 frames a second, and the pixel ratio of a page that is shown
// small, so that they do not draw a whole monitor for a small picture.
(() => {
  // The settings page itself.
  if (window === window.top) return;
  const EVERY_MS = 1000 / 30, SLACK_MS = 4;
  const frame = window.requestAnimationFrame.bind(window), later = window.setTimeout.bind(window);
  let asked = new Map(), batch = asked, ids = 0, waiting = false, last = -Infinity;
  function run(now) {
    waiting = false;
    last = now;
    [batch, asked] = [asked, new Map()];
    for (const f of batch.values()) {
      try { f(now); } catch (e) { window.reportError(e); }
    }
  }
  window.requestAnimationFrame = f => {
    asked.set(++ids, f);
    if (!waiting) {
      waiting = true;
      const ms = last + EVERY_MS - SLACK_MS - performance.now();
      if (ms > 0) later(() => frame(run), ms); else frame(run);
    }
    return ids;
  };
  // Also for one that is due in the frame that is running.
  window.cancelAnimationFrame = id => { asked.delete(id); batch.delete(id); };

  // See `start` in preview.js.
  const ratio = Number((/^nouwall-preview ([\d.]+)$/.exec(window.name) || [])[1]);
  if (ratio > 0) Object.defineProperty(window, 'devicePixelRatio', { get: () => ratio, configurable: true, enumerable: true });
})();
