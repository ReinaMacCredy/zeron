return [==[
(() => {
  const out = (v) => JSON.stringify(v);
  try {
    const request = __REQUEST__;
    const loopback = (h) => h === 'localhost' || h.endsWith('.localhost') || h === '[::1]' || h === '::1' || /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(h);
    const web = /^https?:$/.test(location.protocol);
    const allowed = (doc) => {
      const loc = doc.location;
      if (!/^https?:$/.test(loc.protocol)) return loc.href === 'about:blank' || loc.href === 'about:srcdoc';
      return loopback(loc.hostname) || (request.origins || []).includes(loc.origin);
    };
    const diag = globalThis.__zeronDiag;
    const covering = (covers) => covers.every((c) => {
      const [l, t, w, h] = c.__zeronRect;
      const s = c.isConnected && getComputedStyle(c);
      return s && s.display !== 'none' && s.visibility === 'visible' && s.opacity === '1' && s.backgroundColor === 'rgb(0, 0, 0)'
        && [[l + w / 2, t + h / 2], [l + 1, t + 1], [l + w - 1, t + 1], [l + 1, t + h - 1], [l + w - 1, t + h - 1]]
          .every(([x, y]) => covers.includes(document.elementFromPoint(x, y)));
    });
    const inside = (covers, [l, t, w, h]) => covers.some((c) => {
      const [cl, ct, cw, ch] = c.__zeronRect;
      return l >= cl && t >= ct && l + w <= cl + cw && t + h <= ct + ch;
    });
    if (request.action === 'unmask') {
      for (const [el, value, priority] of globalThis.__zeronMasked || []) {
        el.style.removeProperty('-webkit-text-security');
        if (value) el.style.setProperty('-webkit-text-security', value, priority);
      }
      globalThis.__zeronMasked = [];
      const covers = globalThis.__zeronCovers || [];
      const unreached = globalThis.__zeronUnreached;
      const covered = unreached ? covering(covers) && unreached().every((r) => inside(covers, r)) : undefined;
      globalThis.__zeronUnreached = null;
      for (const c of covers) c.remove();
      globalThis.__zeronCovers = [];
      return out({href: location.href, covered});
    }
    if (request.action === 'drain') {
      if (!allowed(document)) return out({ungranted: web ? location.origin : location.protocol});
      const d = diag ? diag.drain() : {console: [], failed: [], dropped: 0};
      return out({url: location.href, title: document.title, console: d.console, failed: d.failed, dropped: d.dropped});
    }
    if (!web && location.href !== 'about:blank') throw new Error('This page is not http or https; the agent may not act on it.');
    if (web && !allowed(document)) return out({needs: {kind: 'origin', origin: location.origin, url: location.href}});
    const docs = [];
    const walk = (doc, frame, depth, x, y) => {
      docs.push({doc, frame, x, y});
      if (depth > 3) return;
      let i = 0;
      for (const f of doc.querySelectorAll('iframe,frame')) {
        let d = null;
        try { d = f.contentDocument; } catch (_) {}
        if (d && d.documentElement && allowed(d)) {
          const r = f.getBoundingClientRect();
          const cs = doc.defaultView.getComputedStyle(f);
          walk(d, frame === null ? String(i) : frame + '.' + i, depth + 1, x + r.left + f.clientLeft + parseFloat(cs.paddingLeft || 0), y + r.top + f.clientTop + parseFloat(cs.paddingTop || 0));
        }
        i++;
      }
    };
    walk(document, null, 0, 0, 0);
    const roots = (doc) => {
      const found = [doc];
      for (const el of doc.querySelectorAll('*')) if (el.shadowRoot) found.push(el.shadowRoot);
      for (let i = 1; i < found.length && i < 200; i++) for (const el of found[i].querySelectorAll('*')) if (el.shadowRoot && !found.includes(el.shadowRoot)) found.push(el.shadowRoot);
      return found;
    };
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      const view = el.ownerDocument.defaultView;
      return r.width > 0 && r.height > 0 && (!view || view.getComputedStyle(el).visibility !== 'hidden');
    };
    const labelOf = (el) => (el.getAttribute('aria-label') || el.labels?.[0]?.innerText || (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' ? '' : el.innerText) || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('name') || el.getAttribute('alt') || '').trim().replace(/\s+/g, ' ').slice(0, 200);
    const tokens = (el) => String(el.getAttribute?.('autocomplete') || '').toLowerCase().split(/\s+/);
    const sensitive = (el) => !!el && el.tagName === 'INPUT' && (String(el.type).toLowerCase() === 'password' || tokens(el).some((t) => t === 'current-password' || t === 'new-password' || t === 'one-time-code'));
    const labelled = (el) => {
      const doc = el.ownerDocument;
      const ids = String(el.getAttribute('aria-labelledby') || '').split(/\s+/).filter(Boolean);
      return [...(el.labels || [])].map((l) => l.innerText).concat(ids.map((id) => doc.getElementById(id)?.innerText || '')).join(' ');
    };
    const payment = (el) => {
      if (!el || !el.getAttribute) return false;
      if (tokens(el).some((t) => t.startsWith('cc-'))) return true;
      const words = [el.name, el.id, el.getAttribute('aria-label'), el.getAttribute('placeholder'), el.getAttribute('data-elements-stable-field-name'), labelled(el)].join(' ');
      return /card.?(num|no\b|number)|cc.?(num|no\b|number|csc|cvv|exp)|(credit|debit).?card|\b(cvc|cvv|cvv2|cvn|csc)\b|security.?code|card.?(code|verif|holder)|expir|exp.?(date|month|year)|\bmm\s*\/\s*yy|valid.?(thru|through)|kartennummer|num[eé]ro.?de.?(la.?)?carte|n[uú]mero.?de.?(la.?)?tarjeta|n[uú]mero.?do.?cart[aã]o|s[oố].?th[eẻ]/i.test(words);
    };
    const refusePayment = () => out({error: 'This is a payment field; the agent stops here. Ask the person to enter payment details themselves.', blocked_origin: el.ownerDocument.location.origin});
    if (request.action === 'mask') {
      const saved = [];
      for (const {doc} of docs) for (const root of roots(doc)) for (const el of root.querySelectorAll('input')) {
        if (!sensitive(el)) continue;
        saved.push([el, el.style.getPropertyValue('-webkit-text-security'), el.style.getPropertyPriority('-webkit-text-security')]);
        el.style.setProperty('-webkit-text-security', 'disc', 'important');
      }
      globalThis.__zeronMasked = saved;
      for (const [el] of saved) {
        if (el.ownerDocument.defaultView.getComputedStyle(el).getPropertyValue('-webkit-text-security') !== 'disc') throw new Error('A password field could not be masked; no screenshot was taken.');
      }
      const reached = new Set(docs.map(({doc}) => doc));
      const unreached = () => {
        const rects = [];
        for (const {doc, x, y} of docs) for (const root of roots(doc)) for (const f of root.querySelectorAll('iframe,frame,object,embed')) {
          let d = null;
          try { d = f.contentDocument; } catch (_) {}
          if (d && reached.has(d)) continue;
          const r = f.getBoundingClientRect();
          const l = Math.max(0, x + r.left), t = Math.max(0, y + r.top);
          const w = Math.min(innerWidth, x + r.right) - l, h = Math.min(innerHeight, y + r.bottom) - t;
          if (w > 0 && h > 0) rects.push([l, t, w, h]);
        }
        return rects;
      };
      globalThis.__zeronUnreached = unreached;
      const covers = [];
      for (const [fl, ft, fw, fh] of unreached()) {
        const l = Math.max(0, fl - 2), t = Math.max(0, ft - 2);
        const w = Math.min(innerWidth, fl + fw + 2) - l, h = Math.min(innerHeight, ft + fh + 2) - t;
        const c = document.createElement('div');
        c.style.cssText = 'all:initial;display:block;position:fixed;margin:0;padding:0;border:0;box-sizing:border-box;background:#000;z-index:2147483647;pointer-events:auto;'
          + 'left:' + l + 'px;top:' + t + 'px;width:' + w + 'px;height:' + h + 'px;';
        c.__zeronRect = [l, t, w, h];
        if (c.showPopover) c.setAttribute('popover', 'manual');
        document.documentElement.appendChild(c);
        try { c.showPopover?.(); } catch (_) {}
        covers.push(c);
      }
      globalThis.__zeronCovers = covers;
      if (!covering(covers)) {
        for (const c of covers) c.remove();
        globalThis.__zeronCovers = [];
        throw new Error('A frame from another site could not be covered; no screenshot was taken.');
      }
      let frames = 0;
      for (const {doc} of docs) for (const root of roots(doc)) frames += root.querySelectorAll('iframe,frame').length;
      return out({href: location.href, masked: saved.length, covered: covers.length, frames});
    }
    const previous = globalThis.__zeronAutomation;
    if (request.action === 'state') {
      const token = request.snapshot_id;
      const elements = new Map();
      const rows = [];
      let scope = null;
      if (request.ref) {
        scope = previous?.elements.get(request.ref);
        if (!scope || !scope.isConnected) throw new Error('Stale element ref; read state again.');
      }
      const find = (request.find || '').toLowerCase();
      const pick = 'a[href],button,input,textarea,select,summary,[role],[contenteditable=""],[contenteditable="true"],[tabindex]:not([tabindex="-1"]),[onclick]';
      const texts = [];
      for (const {doc, frame} of docs) {
        if (scope && scope.ownerDocument !== doc) continue;
        for (const root of roots(doc)) {
          const candidates = [...root.querySelectorAll(pick)];
          if (root === doc && doc.body && doc.body.isContentEditable && !candidates.includes(doc.body)) candidates.unshift(doc.body);
          for (const el of candidates) {
            if (rows.length >= 300) break;
            if (scope && !scope.contains(el) && scope !== el) continue;
            if (!visible(el)) continue;
            const label = labelOf(el);
            const tag = el.tagName.toLowerCase();
            const value = sensitive(el) ? (el.value ? '[redacted]' : '') : (el.isContentEditable && tag === 'body' ? String(el.innerText || '').slice(0, 500) : String(el.value ?? '').slice(0, 500));
            if (find && !(label + ' ' + value + ' ' + tag).toLowerCase().includes(find)) continue;
            const ref = token.slice(0, 8) + ':' + rows.length;
            elements.set(ref, el);
            const row = {ref, tag, role: el.getAttribute('role') || undefined, label, type: el.type || undefined, value: value || undefined,
              disabled: el.disabled || undefined, checked: (el.type === 'checkbox' || el.type === 'radio') ? !!el.checked : undefined,
              href: tag === 'a' ? String(el.href || '').slice(0, 300) : undefined, frame: frame === null ? undefined : frame,
              editable: el.isContentEditable || undefined};
            if (tag === 'select') row.options = [...el.options].slice(0, 30).map((o) => ({value: o.value, text: o.text.trim().slice(0, 100), selected: o.selected || undefined}));
            rows.push(row);
          }
        }
        const body = scope && scope.ownerDocument === doc ? scope : doc.body;
        if (body) texts.push((frame === null ? '' : '[frame ' + frame + ']\n') + (body.innerText || ''));
      }
      globalThis.__zeronAutomation = {elements, url: location.href};
      let text = texts.join('\n');
      if (find) text = text.split('\n').filter((line) => line.toLowerCase().includes(find)).slice(0, 200).join('\n');
      const truncated = text.length > 24000;
      const frames = docs.length - 1;
      return out({url: location.href, title: document.title, text: text.slice(0, 24000), truncated: truncated || undefined, elements: rows,
        scope: 'Top frame, ' + frames + ' same-origin frame(s) and open shadow roots; cross-origin frames are not read.'});
    }
    if (request.action === 'wait_check') {
      let met = location.href !== 'about:blank';
      if (met && request.text) {
        const want = String(request.text).toLowerCase();
        met = docs.some(({doc}) => String(doc.body?.innerText || '').toLowerCase().includes(want));
      }
      if (met && request.ref) {
        const el = previous?.elements.get(request.ref);
        met = !!el && el.isConnected && visible(el);
      }
      if (met && request.quiet) met = document.readyState === 'complete' && (!diag || (Date.now() - diag.lastChange > 500 && diag.inflight === 0));
      return out({met});
    }
    if (request.action === 'diagnostics') return out({effect: 'none'});
    if (request.action === 'evaluate') {
      const value = (0, eval)(String(request.script));
      let shown;
      try { shown = JSON.parse(JSON.stringify(value ?? null)); } catch (_) { shown = String(value); }
      return out({value: shown, world: 'isolated: the page DOM, not its JavaScript globals'});
    }
    const scrolled = () => ({scroll_y: Math.round(scrollY), scroll_height: document.documentElement.scrollHeight, viewport_height: innerHeight});
    if (request.action === 'scroll' && !request.ref) {
      window.scrollBy(0, request.delta_y);
      return out({effect: 'dispatched-unknown', ...scrolled(), note: 'Read state to verify the result.'});
    }
    if (previous?.url !== location.href) throw new Error('Navigation invalidated refs; read state again.');
    const el = previous?.elements.get(request.ref);
    if (!el || !el.isConnected) throw new Error('Stale element ref; read state again.');
    if (!allowed(el.ownerDocument)) throw new Error('This element is in a frame the agent may not act on.');
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') throw new Error('Element is disabled.');
    if (!visible(el)) throw new Error('Element is hidden.');
    const view = el.ownerDocument.defaultView;
    const fire = (type) => el.dispatchEvent(new Event(type, {bubbles: true}));
    const done = (extra) => out({effect: 'dispatched-unknown', input_route: 'dom_event', note: 'DOM events sent; read state to verify application behavior.', ...extra});
    if (request.action === 'scroll') {
      if (typeof request.delta_y === 'number') el.scrollBy(0, request.delta_y); else el.scrollIntoView({block: 'center'});
      return done(scrolled());
    }
    try { el.scrollIntoView({block: 'nearest'}); } catch (_) {}
    if (request.action === 'click') {
      el.click();
      return done();
    }
    const setValue = (text) => {
      let proto = Object.getPrototypeOf(el);
      while (proto && !Object.getOwnPropertyDescriptor(proto, 'value')) proto = Object.getPrototypeOf(proto);
      const d = proto && Object.getOwnPropertyDescriptor(proto, 'value');
      if (d && d.set) d.set.call(el, text); else el.value = text;
    };
    if (request.action === 'type') {
      if (payment(el)) return refusePayment();
      if (el.readOnly) throw new Error('Element is read-only.');
      if (sensitive(el)) {
        const loc = el.ownerDocument.location;
        if (!(request.sign_in || []).includes(loc.origin)) return out({needs: {kind: 'sign_in', origin: loc.origin, url: loc.href}});
      }
      if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') setValue(request.text);
      else if (el.isContentEditable) el.textContent = request.text;
      else throw new Error('Element is not writable.');
      el.focus?.();
      fire('input'); fire('change');
      return done();
    }
    if (request.action === 'select') {
      if (el.tagName !== 'SELECT') throw new Error('select needs the ref of a select element.');
      if (payment(el)) return refusePayment();
      const want = String(request.value);
      const options = [...el.options];
      const option = options.find((o) => o.value === want) || options.find((o) => o.text.trim() === want) || options.find((o) => o.text.trim().toLowerCase() === want.toLowerCase());
      if (!option) throw new Error('No option matches ' + JSON.stringify(want) + '; options are ' + JSON.stringify(options.slice(0, 30).map((o) => o.text.trim())));
      if (option.disabled) throw new Error('That option is disabled.');
      el.value = option.value;
      option.selected = true;
      fire('input'); fire('change');
      return done({selected: {value: option.value, text: option.text.trim()}});
    }
    if (request.action === 'press') {
      const key = String(request.key);
      const target = el;
      if (payment(target) || payment(target.ownerDocument.activeElement)) return refusePayment();
      const secret = sensitive(target) ? target : sensitive(target.ownerDocument.activeElement) ? target.ownerDocument.activeElement : null;
      if (secret && !(request.sign_in || []).includes(secret.ownerDocument.location.origin)) {
        const loc = secret.ownerDocument.location;
        return out({needs: {kind: 'sign_in', origin: loc.origin, url: loc.href}});
      }
      target.focus?.();
      for (const now of [target, target.ownerDocument.activeElement]) {
        if (payment(now)) return refusePayment();
        if (sensitive(now) && !(request.sign_in || []).includes(now.ownerDocument.location.origin)) {
          const loc = now.ownerDocument.location;
          return out({needs: {kind: 'sign_in', origin: loc.origin, url: loc.href}});
        }
      }
      const named = {Enter: 13, Tab: 9, Escape: 27, Backspace: 8, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Delete: 46};
      const keyCode = named[key] ?? (key.length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
      const init = {key, code: key.length === 1 ? 'Key' + key.toUpperCase() : key, keyCode, which: keyCode, bubbles: true, cancelable: true, composed: true};
      const down = target.dispatchEvent(new view.KeyboardEvent('keydown', init));
      if (key.length === 1) target.dispatchEvent(new view.KeyboardEvent('keypress', init));
      let effect = 'events only';
      if (down && key === 'Enter' && (target.tagName === 'INPUT') && target.form) {
        if (target.form.requestSubmit) target.form.requestSubmit(); else target.form.submit();
        effect = 'submitted the form';
      } else if (down && key === 'Enter' && (target.tagName === 'BUTTON' || target.tagName === 'A')) {
        target.click();
        effect = 'clicked';
      } else if (down && key === 'Tab') {
        const focusable = [...el.ownerDocument.querySelectorAll('a[href],button,input,select,textarea,[tabindex]:not([tabindex="-1"])')].filter((x) => !x.disabled && visible(x));
        const next = focusable[focusable.indexOf(target) + 1];
        if (next) { next.focus(); effect = 'moved focus'; }
      }
      target.dispatchEvent(new view.KeyboardEvent('keyup', init));
      return done({default_action: effect});
    }
    if (request.action === 'upload') {
      if (el.tagName !== 'INPUT' || String(el.type).toLowerCase() !== 'file') throw new Error('upload needs the ref of a file input.');
      const transfer = new view.DataTransfer();
      for (const f of request.files || []) {
        const raw = atob(f.data);
        const bytes = new Uint8Array(raw.length);
        for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
        transfer.items.add(new view.File([bytes], f.name, {type: f.type}));
        if (!el.multiple) break;
      }
      el.files = transfer.files;
      fire('input'); fire('change');
      return done({files: [...el.files].map((f) => ({name: f.name, size: f.size}))});
    }
    throw new Error('Unsupported DOM action.');
  } catch (e) {
    return out({error: String((e && e.message) || e)});
  }
})()
]==]
