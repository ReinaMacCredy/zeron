return [==[
(() => {
  let last = 0;
  const heard = (e) => {
    if (!e.isTrusted || globalThis.__zeronActing) return;
    const now = Date.now();
    if (now - last < 500) return;
    last = now;
    try { window.zgx.postMessage({kind: 'zeron.person'}); } catch (_) {}
  };
  document.addEventListener('pointerdown', heard, true);
  document.addEventListener('keydown', heard, true);
  document.addEventListener('input', heard, true);
})();
]==]
