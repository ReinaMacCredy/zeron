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
  // Not `input`: a page's own execCommand makes a trusted one. `textInput` is what dictation and the emoji picker send.
  for (const type of ['pointerdown', 'keydown', 'paste', 'drop', 'compositionstart', 'textInput']) document.addEventListener(type, heard, true);
})();
]==]
