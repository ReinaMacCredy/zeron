return [==[
(() => {
  if (globalThis.__zeronDiag) return;
  const MOST = 50;
  const state = {console: [], failed: [], dropped: 0, lastChange: Date.now(), inflight: 0, shim: false};
  const keep = (list, item) => {
    if (list.length >= MOST) { list.shift(); state.dropped++; }
    list.push(item);
  };
  const clip = (v, n) => (v === undefined || v === null) ? undefined : String(v).slice(0, n);
  const heard = (d) => {
    if (!d || typeof d !== 'object') return;
    if (d.kind === 'ready') { state.shim = true; return; }
    if (d.kind === 'start') { state.inflight++; state.lastChange = Date.now(); return; }
    if (d.kind === 'end') { state.inflight = Math.max(0, state.inflight - 1); state.lastChange = Date.now(); return; }
    if (d.kind === 'request') {
      keep(state.failed, {url: clip(d.url, 500), method: clip(d.method || 'GET', 10), status: Number(d.status) || 0, error: clip(d.error, 300), via: clip(d.via, 10)});
      return;
    }
    keep(state.console, {kind: clip(d.kind, 20), text: clip(d.text, 1000), source: clip(d.source, 300), line: Number(d.line) || undefined});
  };
  document.addEventListener('zeron-diagnostic', (e) => {
    try { heard(JSON.parse(String(e.detail))); } catch (_) {}
  }, true);
  addEventListener('error', (e) => {
    if (state.shim) return;
    if (e.target && e.target !== window && e.target.tagName) return;
    heard({kind: 'error', text: e.message, source: e.filename, line: e.lineno});
  }, true);
  addEventListener('unhandledrejection', (e) => {
    if (state.shim) return;
    heard({kind: 'rejection', text: e.reason instanceof Error ? String(e.reason) + '\n' + (e.reason.stack || '') : String(e.reason)});
  });
  try {
    new PerformanceObserver((list) => {
      if (state.shim) return;
      for (const entry of list.getEntries()) {
        const status = entry.responseStatus;
        if (typeof status === 'number' && status >= 400) heard({kind: 'request', url: entry.name, status, via: entry.initiatorType});
      }
    }).observe({type: 'resource', buffered: true});
  } catch (_) {}
  const watch = () => new MutationObserver(() => { state.lastChange = Date.now(); }).observe(document, {subtree: true, childList: true, attributes: true, characterData: true});
  try { watch(); } catch (_) {}
  state.drain = () => {
    const take = (list) => list.splice(0);
    const d = {console: take(state.console), failed: take(state.failed), dropped: state.dropped};
    state.dropped = 0;
    return d;
  };
  globalThis.__zeronDiag = state;
  const shim = "(" + function () {
    if (window.__zeronShim) return;
    Object.defineProperty(window, '__zeronShim', {value: true});
    const send = (d) => { try { document.dispatchEvent(new CustomEvent('zeron-diagnostic', {detail: JSON.stringify(d)})); } catch (_) {} };
    const describe = (e) => { try { return e instanceof Error ? String(e) + (e.stack ? '\n' + e.stack : '') : String(e); } catch (_) { return 'unreadable value'; } };
    const text = (args) => args.map((a) => { try { return a instanceof Error ? describe(a) : typeof a === 'string' ? a : JSON.stringify(a); } catch (_) { return String(a); } }).join(' ');
    for (const level of ['error', 'warn']) {
      const original = console[level];
      console[level] = function (...args) { send({kind: 'console.' + level, text: text(args)}); return original.apply(this, args); };
    }
    addEventListener('error', (e) => {
      if (e.target && e.target !== window && e.target.tagName) { send({kind: 'request', url: e.target.src || e.target.href, status: 0, error: 'failed to load', via: e.target.tagName.toLowerCase()}); return; }
      send({kind: 'error', text: e.error ? describe(e.error) : e.message, source: e.filename, line: e.lineno});
    }, true);
    addEventListener('unhandledrejection', (e) => send({kind: 'rejection', text: describe(e.reason)}));
    const fetch = window.fetch;
    if (fetch) window.fetch = function (...args) {
      const input = args[0];
      const url = String(input && input.url || input);
      const method = String(args[1] && args[1].method || input && input.method || 'GET');
      send({kind: 'start'});
      return fetch.apply(this, args).then((r) => { send({kind: 'end'}); if (!r.ok) send({kind: 'request', url: r.url || url, method, status: r.status, via: 'fetch'}); return r; },
        (e) => { send({kind: 'end'}); send({kind: 'request', url, method, status: 0, error: String(e), via: 'fetch'}); throw e; });
    };
    const open = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, url, ...rest) {
      this.addEventListener('loadstart', () => send({kind: 'start'}), {once: true});
      this.addEventListener('loadend', () => { send({kind: 'end'}); if (this.status === 0 || this.status >= 400) send({kind: 'request', url: String(url), method: String(method), status: this.status, via: 'xhr'}); }, {once: true});
      return open.call(this, method, url, ...rest);
    };
    send({kind: 'ready'});
  } + ")()";
  const inject = () => {
    const s = document.createElement('script');
    s.textContent = shim;
    (document.head || document.documentElement).appendChild(s);
    s.remove();
  };
  if (document.documentElement) inject();
  else {
    const wait = new MutationObserver(() => { if (document.documentElement) { wait.disconnect(); inject(); } });
    wait.observe(document, {childList: true});
  }
})();
]==]
