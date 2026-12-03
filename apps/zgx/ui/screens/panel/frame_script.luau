return [==[
(() => {
  if (window === window.top) {
    addEventListener('pageshow', (e) => { if (e.persisted) globalThis.__zeronRestored = true; });
    return;
  }
  const above = [...(location.ancestorOrigins || [])];
  const top = above[above.length - 1];
  const reached = above.length <= 5 && above.slice(0, -1).every((origin) => origin === top);
  const id = Math.random().toString(36).slice(2) + Date.now().toString(36);
  const post = (kind) => { try { window.zgx.postMessage({kind, id, reached}); } catch (_) {} };
  post('zeron.frame');
  addEventListener('pagehide', () => post('zeron.frame_gone'));
})();
]==]
