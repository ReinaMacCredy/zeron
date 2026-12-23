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
    if (request.action === 'unmask') {
      for (const [el, value, priority] of globalThis.__zeronMasked || []) {
        el.style.removeProperty('-webkit-text-security');
        if (value) el.style.setProperty('-webkit-text-security', value, priority);
      }
      globalThis.__zeronMasked = [];
      if (!web || !allowed(document)) return out({href: location.href});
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
    const unreadable = () => {
      const reached = new Set(docs.map(({doc}) => doc));
      let frames = 0, unreached = 0;
      for (const {doc} of docs) for (const root of roots(doc)) for (const f of root.querySelectorAll('iframe,frame,object,embed')) {
        if (f.tagName === 'IFRAME' || f.tagName === 'FRAME') frames++;
        let d = null;
        try { d = f.contentDocument; } catch (_) {}
        if (!d || !reached.has(d)) unreached++;
      }
      return {frames, unreached};
    };
    if (request.action === 'unmask') {
      const {frames, unreached} = unreadable();
      return out({href: location.href, frames, clean: !unreached && !globalThis.__zeronRestored});
    }
    if (request.action === 'mask') {
      if (globalThis.__zeronRestored) throw new Error("This page was restored from history, so its frames cannot be counted and no screenshot was taken; reload it first, or use state instead.");
      const {frames, unreached} = unreadable();
      if (unreached) throw new Error("This page has a frame the screenshot cannot read (another site's frame, an object or embed), so no screenshot was taken; use state instead.");
      const saved = [];
      for (const {doc} of docs) for (const root of roots(doc)) for (const el of root.querySelectorAll('input')) {
        if (!sensitive(el) && !payment(el)) continue;
        saved.push([el, el.style.getPropertyValue('-webkit-text-security'), el.style.getPropertyPriority('-webkit-text-security')]);
        el.style.setProperty('-webkit-text-security', 'disc', 'important');
      }
      globalThis.__zeronMasked = saved;
      for (const [el] of saved) {
        if (el.ownerDocument.defaultView.getComputedStyle(el).getPropertyValue('-webkit-text-security') !== 'disc') throw new Error('A password field could not be masked; no screenshot was taken.');
      }
      return out({href: location.href, masked: saved.length, frames});
    }
    if (request.action === 'mark') {
      globalThis.__zeronLeft = request.snapshot_id;
      return out({url: location.href});
    }
    if (request.action === 'pulse') return out({url: location.href, left: globalThis.__zeronLeft, ready: document.readyState === 'complete', idle: diag ? Date.now() - diag.lastChange : undefined, inflight: diag ? diag.inflight : 0});
    const previous = globalThis.__zeronAutomation;
    const survey = (request, name) => {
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
            const value = sensitive(el) || payment(el) ? (el.value ? '[redacted]' : '') : (el.isContentEditable && tag === 'body' ? String(el.innerText || '').slice(0, 500) : String(el.value ?? '').slice(0, 500));
            if (find && !(label + ' ' + value + ' ' + tag).toLowerCase().includes(find)) continue;
            const ref = name(el);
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
      let text = texts.join('\n');
      if (find) text = text.split('\n').filter((line) => line.toLowerCase().includes(find)).slice(0, 200).join('\n');
      return {elements, rows, text};
    };
    const naming = (prefix, names, next) => {
      const name = (el) => {
        if (!names.has(el)) names.set(el, prefix + ':' + name.next++);
        return names.get(el);
      };
      name.next = next;
      return name;
    };
    const linesOf = (text) => {
      const counts = new Map();
      for (const raw of text.split('\n')) {
        const line = raw.trim().replace(/\s+/g, ' ');
        if (line) counts.set(line, (counts.get(line) || 0) + 1);
      }
      return counts;
    };
    const remember = (page, elements, prefix, names, next) => {
      globalThis.__zeronAutomation = {elements, url: location.href, prefix, names, next, rows: new Map(page.rows.map((row) => [row.ref, row])), lines: linesOf(page.text)};
    };
    if (request.action === 'state') {
      const prefix = request.snapshot_id.slice(0, 8);
      const names = new Map();
      const name = naming(prefix, names, 0);
      const page = survey(request, name);
      const whole = request.find || request.ref ? survey({}, name) : page;
      remember(whole, new Map([...whole.elements, ...page.elements]), prefix, names, name.next);
      const truncated = page.text.length > 24000;
      const frames = docs.length - 1;
      return out({url: location.href, title: document.title, text: page.text.slice(0, 24000), truncated: truncated || undefined, elements: page.rows,
        scope: 'Top frame, ' + frames + ' same-origin frame(s) and open shadow roots; cross-origin frames are not read.'});
    }
    if (request.action === 'changes') {
      if (!previous) {
        const prefix = request.snapshot_id.slice(0, 8);
        const names = new Map();
        const name = naming(prefix, names, 0);
        const page = survey({}, name);
        remember(page, page.elements, prefix, names, name.next);
        return out({new_page: true, title: document.title, text: page.text.slice(0, 8000), elements: page.rows.slice(0, 100), truncated: page.text.length > 8000 || page.rows.length > 100 || undefined});
      }
      const name = naming(previous.prefix, previous.names, previous.next);
      const page = survey({}, name);
      const elements = new Map([...previous.elements, ...page.elements]);
      const content = (row) => JSON.stringify({...row, ref: undefined});
      const tally = (rows) => {
        const counts = new Map();
        for (const row of rows) counts.set(content(row), (counts.get(content(row)) || 0) + 1);
        return counts;
      };
      const shown = new Set(page.rows.map((row) => row.ref));
      const beyond = [], left = new Map();
      for (const [ref, row] of previous.rows) {
        if (shown.has(ref)) continue;
        const el = elements.get(ref);
        if (el && el.isConnected && visible(el)) beyond.push(row); else left.set(content(row), row);
      }
      // A redraw swaps a node for an identical one; its ref carries over only when no other element looks the same.
      const was = tally(previous.rows.values()), is = tally(page.rows);
      for (const row of page.rows) {
        const key = content(row);
        if (previous.rows.has(row.ref) || !left.has(key) || was.get(key) !== 1 || is.get(key) !== 1) continue;
        const el = elements.get(row.ref);
        elements.delete(row.ref);
        row.ref = left.get(key).ref;
        previous.names.set(el, row.ref);
        elements.set(row.ref, el);
        left.delete(key);
      }
      const came = [], changed = [];
      for (const row of page.rows) {
        const old = previous.rows.get(row.ref);
        if (!old) { came.push(row); continue; }
        const now = {ref: row.ref, label: row.label};
        let differs = false;
        for (const key of new Set([...Object.keys(old), ...Object.keys(row)])) {
          if (JSON.stringify(old[key]) === JSON.stringify(row[key])) continue;
          now[key] = row[key] === undefined ? null : row[key];
          differs = true;
        }
        if (differs) changed.push(now);
      }
      const gone = [];
      for (const [ref, row] of previous.rows) {
        if (page.rows.some((now) => now.ref === ref) || beyond.includes(row)) continue;
        gone.push({ref, label: row.label});
        elements.delete(ref);
      }
      const lines = linesOf(page.text);
      const labels = new Set([...came, ...changed].map((row) => row.label));
      const extra = (more, less) => [...more].filter(([line, count]) => count > (less.get(line) || 0) && !labels.has(line)).map(([line]) => line);
      const added = extra(lines, previous.lines).join('\n'), removed = extra(previous.lines, lines).join('\n');
      const most = 40;
      const cut = came.length > most || changed.length > most || gone.length > most || added.length > 4000 || removed.length > 1000;
      remember({rows: [...page.rows, ...beyond], text: page.text}, elements, previous.prefix, previous.names, name.next);
      const list = (rows) => rows.length ? rows.slice(0, most) : undefined;
      return out({came: list(came), changed: list(changed), gone: list(gone), text: added.slice(0, 4000) || undefined, text_gone: removed.slice(0, 1000) || undefined,
        truncated: cut || undefined, nothing: !(came.length || changed.length || gone.length || added || removed) || undefined});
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
      globalThis.__zeronActing = true;
      try { el.click(); } finally { globalThis.__zeronActing = false; }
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
