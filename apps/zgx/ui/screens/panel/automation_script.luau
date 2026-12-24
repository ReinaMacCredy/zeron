return [==[
(() => {
  const out = (v) => JSON.stringify(v);
  // What the agent put on this page itself, from before a sign-in too: `hide` must read the same whether or not it holds what the person typed.
  const own = globalThis.__zeronOwn ||= {texts: [], fields: new WeakMap()};
  const secrets = () => globalThis.__zeronSecrets || [];
  const formsOf = (text) => {
    const encoded = encodeURIComponent(text);
    return [...new Set([text, text.replace(/\s+/g, ' '), encoded, encoded.replace(/%20/g, '+'), JSON.stringify(text).slice(1, -1)])];
  };
  const small = (text) => text.replace(/[A-Z]+/g, (x) => x.toLowerCase());
  const solid = (text) => /^[!-~]+$/.test(text) && /[^a-z]/i.test(text);
  const piecesOf = (size) => {
    if (own.size !== size) Object.assign(own, {size, read: 0, pieces: new Set(), forms: []});
    for (; own.read < own.texts.length; own.read++) for (const form of own.forms[own.read] = formsOf(own.texts[own.read])) {
      const text = small(form);
      for (let i = 0; i + size <= text.length; i++) own.pieces.add(text.slice(i, i + size));
    }
    return own.pieces;
  };
  const eachRun = (cover, tell) => {
    for (let i = 0; i < cover.length; i++) {
      if (!cover[i]) continue;
      let end = i;
      while (cover[end]) end++;
      tell(i, end);
      i = end;
    }
  };
  // Hidden: what the person typed, every number as long as an all-digit one, and any piece of the agent's own text that is long enough to be it.
  // Never "only the piece that matches": that tells the agent which guess was right. The agent's text repeated whole is no answer, so it stays.
  const cover = (s) => {
    const hit = new Uint8Array(s.length);
    if (secrets().length) {
      const size = secrets().every((x) => x.length >= 8) ? 8 : 4;
      const pieces = piecesOf(size), text = pieces.size ? small(s) : '';
      for (let i = 0; i + size <= text.length; i++) if (pieces.has(text.slice(i, i + size))) hit.fill(1, i, i + size);
      if (secrets().every(solid)) {
        const words = hit.slice();
        for (const space of s.matchAll(/[^!-~]+/g)) words.fill(0, space.index, space.index + space[0].length);
        hit.fill(0);
        eachRun(words, (i, end) => { if (end - i >= size && solid(s.slice(i, end))) hit.fill(1, i, end); });
      }
      for (const secret of secrets()) for (let i = s.indexOf(secret); i >= 0; i = s.indexOf(secret, i + 1)) hit.fill(1, i, i + secret.length);
      const whole = [];
      if (pieces.size && hit.includes(1)) for (const form of own.forms.flat()) {
        if (form.length >= size) for (let i = s.indexOf(form); i >= 0; i = s.indexOf(form, i + 1)) whole.push([i, i + form.length]);
      }
      if (whole.length) eachRun(hit.slice(), (i, end) => { if (whole.some(([from, to]) => from <= i && end <= to)) hit.fill(0, i, end); });
    }
    if (globalThis.__zeronDigits) for (const number of s.matchAll(new RegExp('\\d{' + globalThis.__zeronDigits + ',}', 'g'))) hit.fill(1, number.index, number.index + number[0].length);
    return hit;
  };
  let hid = false;
  const hide = (text) => {
    const s = String(text);
    if (!secrets().length && !globalThis.__zeronDigits) return s;
    let shown = '', at = 0;
    eachRun(cover(s), (i, end) => { shown += s.slice(at, i) + '[redacted]'; at = end; hid = true; });
    return shown + s.slice(at);
  };
  // The app reads the origin, whose port may be a number.
  const hideUrl = (url) => {
    const origin = /^[a-z][a-z\d+.-]*:\/\/[^\/?#\s@]*(?=[\/?#]|$)/i.exec(url)?.[0] || '';
    return origin + hide(String(url).slice(origin.length));
  };
  const told = (answer) => out(hid ? {...answer, note: 'On this page [redacted] covers what the person typed, and text or numbers that could be it. Once the sign-in is done, reload the page to read them.'} : answer);
  try {
    const request = __REQUEST__;
    const loopback = (h) => h === 'localhost' || h.endsWith('.localhost') || h === '[::1]' || h === '::1' || /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(h);
    const web = /^https?:$/.test(location.protocol);
    const noQuery = (loc) => /^https?:$/.test(loc.protocol) ? loc.origin + loc.pathname : loc.href;
    // After a sign-in the query may hold what was typed.
    const address = (loc) => hideUrl(request.bare || globalThis.__zeronFilled ? noQuery(loc) : loc.href);
    const originOf = (doc) => doc.defaultView ? doc.defaultView.origin : doc.location.origin;
    const filling = request.action === 'fill' || request.action === 'fill_check';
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
      if (!web || !allowed(document)) return out({href: address(location)});
    }
    if (request.action === 'drain') {
      if (!allowed(document)) return out({ungranted: web ? location.origin : location.protocol});
      const d = diag ? diag.drain() : {console: [], failed: [], dropped: 0};
      const clean = (item) => Object.fromEntries(Object.entries(item).map(([key, v]) => [key, typeof v !== 'string' ? v : key === 'url' || key === 'source' ? hideUrl(v) : hide(v)]));
      return out({url: address(location), title: hide(document.title), console: d.console.map(clean), failed: d.failed.map(clean), dropped: d.dropped});
    }
    if (filling && !(web && allowed(document))) return out({outcome: 'moved'});
    if (!web && location.href !== 'about:blank') throw new Error('This page is not http or https; the agent may not act on it.');
    if (web && !allowed(document)) return out({needs: {kind: 'origin', origin: location.origin, url: hideUrl(noQuery(location))}});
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
    const known = new Map();
    const roots = (doc) => {
      if (known.has(doc)) return known.get(doc);
      const found = [doc];
      known.set(doc, found);
      for (const el of doc.querySelectorAll('*')) if (el.shadowRoot) found.push(el.shadowRoot);
      for (let i = 1; i < found.length && i < 200; i++) for (const el of found[i].querySelectorAll('*')) if (el.shadowRoot && !found.includes(el.shadowRoot)) found.push(el.shadowRoot);
      return found;
    };
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      const view = el.ownerDocument.defaultView;
      return r.width > 0 && r.height > 0 && (!view || view.getComputedStyle(el).visibility !== 'hidden');
    };
    const labelOf = (el) => (el.getAttribute('aria-label') || el.labels?.[0]?.innerText || (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' ? '' : el.innerText) || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('name') || el.getAttribute('alt') || '').trim().replace(/\s+/g, ' ');
    // The agent knows what it typed there, so a field that still holds exactly that hides nothing.
    const typedHere = (el) => own.fields.has(el) && own.fields.get(el) === el.value;
    const shown = (row, el) => ({...row, role: row.role && hide(row.role).slice(0, 200), label: hide(row.label).slice(0, 200),
      value: row.value && (typedHere(el) ? row.value : hide(row.value)).slice(0, 500), href: row.href && hideUrl(row.href).slice(0, 300),
      options: row.options && row.options.map((o) => ({...o, value: hide(o.value), text: hide(o.text).slice(0, 100)}))});
    const tokens = (el) => String(el.getAttribute?.('autocomplete') || '').toLowerCase().split(/\s+/);
    const labelled = (el) => {
      const doc = el.ownerDocument;
      const ids = String(el.getAttribute('aria-labelledby') || '').split(/\s+/).filter(Boolean);
      return [...(el.labels || [])].map((l) => l.innerText).concat(ids.map((id) => doc.getElementById(id)?.innerText || ''));
    };
    const namesOf = (el) => [el.name, el.id, el.getAttribute('aria-label'), el.getAttribute('placeholder'), el.getAttribute('data-elements-stable-field-name'), ...labelled(el)].filter(Boolean)
      .map((name) => String(name).normalize('NFC').replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[_\s-]+/g, ' ').trim().slice(0, 300));
    const wordsOf = (el) => namesOf(el).join(' ');
    const typeOf = (el) => String(el.type).toLowerCase();
    // A site's "show password" turns the field into plain text, so a field stays hidden once it was a password.
    const seen = globalThis.__zeronSeen ||= new WeakSet();
    const watched = globalThis.__zeronWatched ||= new WeakSet();
    if (!['unmask', 'wait_check', 'diagnostics'].includes(request.action)) {
      for (const {doc} of docs) for (const root of roots(doc)) {
        if (watched.has(root)) continue;
        watched.add(root);
        new MutationObserver((changes) => {
          for (const change of changes) if (String(change.oldValue).toLowerCase() === 'password') seen.add(change.target);
        }).observe(root, {subtree: true, attributes: true, attributeFilter: ['type'], attributeOldValue: true});
      }
    }
    const cardNames = String.raw`kartennummer|kreditkarte|num[eé]ro de (la )?carte\b(?! d.identit)|n[uú]mero de (la )?tarjeta|n[uú]mero do cart[aã]o|numero (della )?carta\b(?! d.identit)|kaartnummer|номер\S* (\S+ )?карт|s[oố] ?thẻ|chủ thẻ|tên trên thẻ|カード ?番号|カード ?名義|クレジットカード|卡号|卡號|信用卡|银行卡|銀行卡|持卡人|카드 ?번호|신용 ?카드|카드 ?소유자|\biban\b`;
    const cardWords = new RegExp(String.raw`card|\b(cvc|cvv|cvv2|cvn|csc)\b|cc.?(num|no\b|name|csc|cvv|exp)|expir(y|ation)|exp.?(date|month|year)|\bmm\s*\/\s*yy|valid.?(thru|through)|\bcarte\b|tarjeta|cart[aã]o|` + cardNames, 'i');
    const paymentWords = new RegExp(String.raw`card.?(num|no\b|#|number)|\bcard.?pin\b|cc.?(num|no\b|number|name|csc|cvv|exp)|(credit|debit).?card|(name|number) on (the |your )?((credit|debit|bank|payment) )?card\b|\b(cvc|cvv|cvv2|cvn|csc)\b|security.?code|card.?(code|verif|holder)|expir|exp.?(date|month|year)|\bmm\s*\/\s*yy|valid.?(thru|through)|bank account (num|no\b)|routing (num|no\b)|` + cardNames, 'i');
    // A Vietnamese card field without its accents reads as two English words, so only when they are the whole name.
    const bareCard = (name) => /^(\w+ )?so ?the$/i.test(name);
    // The sample number a card or an IBAN field shows; 0000-0... is a researcher's ORCID.
    const cardSample = (el) => {
      const sample = String(el.getAttribute('placeholder') || '').trim();
      return /^([a-z.:]+ )*(([\d•●*]{4}[ -]){3}[\d•●*]{4}|\d{16})$/i.test(sample) && !/^0000-0/.test(sample) || /^([a-z.:]+ )*[A-Z]{2}\d{2}( ?[A-Z\d]{4}){3}/.test(sample);
    };
    const searchNamed = (x) => typeOf(x) === 'search' || /search|query|\btìm\b|検索|搜索|검색|поиск/i.test(wordsOf(x));
    const codeWords = /one.?time|\botp|otp\b|\b[2m]fa\b|two.?(factor|step)|(verif\w*|security|auth\w*|log.?in|sign.?in|access|confirm\w*|sms|text|e.?mail|digit|backup|recovery).{0,12}(code|pin)\b|\bpass.?code|(best[aä]tigungs|sicherheits|einmal|verifizierungs|anmelde)code|code de (v[eé]rification|s[eé]curit[eé]|confirmation)|c[oó]digo de (verifica|seguran|segurid|confirma)|m[aã] (x[aá]c|otp)|验证码|驗證碼|認証コード|確認コード|인증 ?(번호|코드)/i;
    const cvcWords = /security.{0,4}code|sicherheitscode|code de s[eé]curit[eé]|c[oó]digo de segur/i;
    const otherCodes = /zip|postal|post.?code|promo|coupon|discount|gift|voucher|referr|invit|country|\barea|dial|currenc|product|\bitem|\bsku\b|booking|reserv|\border|track|bar.?code|\bqr\b|colou?r|language|source|branch|swift|\bsort\b|\btax\b|\bvat\b/i;
    const boxesOf = (el) => {
      if (el.maxLength !== 1) return null;
      for (let up = el.parentNode, i = 0; up && up.querySelectorAll && i < 5; up = up.parentNode, i++) {
        const inputs = [...up.querySelectorAll('input')].filter(visible);
        if (inputs.length > 8 || inputs.some((x) => x.maxLength !== 1)) return null;
        if (inputs.length >= 4) return inputs;
      }
      return null;
    };
    const cardNear = (el) => [...el.getRootNode().querySelectorAll('input,select')].some((x) => x !== el && x.form === el.form && (tokens(x).some((t) => t.startsWith('cc-')) || cardWords.test(wordsOf(x))));
    // "PIN code" is a postal code on an Indian address form.
    const postalPin = (el) => /\bpin ?code\b/i.test(wordsOf(el)) && (/deliver|postal|\barea\b|address/i.test(wordsOf(el)) || [...el.getRootNode().querySelectorAll('input,textarea,select')].some((x) => x.form === el.form && (tokens(x).some((t) => /^(postal-code|address-|street-address)/.test(t)) || /\b(address|street|city|landmark|locality|district)\b/i.test(wordsOf(x)))));
    const isCode = (el) => {
      if (!['text', 'tel', 'number', 'password'].includes(typeOf(el))) return false;
      const auto = tokens(el);
      if (auto.includes('one-time-code')) return true;
      if (auto.some((t) => t.startsWith('cc-') || t === 'current-password' || t === 'new-password')) return false;
      const words = wordsOf(el);
      if (cardWords.test(words) || otherCodes.test(words) || postalPin(el)) return false;
      if (boxesOf(el)) return true;
      const most = el.maxLength;
      if (!codeWords.test(words)) return /\bcode\b/i.test(words) && (most < 0 ? el.inputMode === 'numeric' : most >= 4 && most <= 8);
      if (most >= 0 && (most < 4 || most > 12)) return false;
      // A card form calls its CVC a security code too.
      return !cvcWords.test(words) || !(most === 4 || cardNear(el));
    };
    const codes = new Map();
    const code = (el) => {
      if (!el || el.tagName !== 'INPUT') return false;
      if (!codes.has(el)) codes.set(el, isCode(el));
      return codes.get(el);
    };
    const passwordWords = /pass ?(word|wd|phrase|wort)(?!s\b|less)|\bpwd\b|kennwort|mot de passe|contrase[nñ]a(?!s)|\bsenha\b|wachtwoord(?!en)|l[oö]senord|has[lł]o\b|парол|m[aậ]t kh[aẩ]u|密码|密碼|パスワード|暗証番号|비밀번호|รหัสผ่าน/i;
    // A field about a password: a search, a hint, the address a reset goes to.
    const aboutPassword = /search|\bfind\b|filter|look ?up|manager|\bhint\b|\bhow\b|\bwhy\b|\be\.?g\b|\btìm\b|quản lý|检索|搜索|検索|管理|マネージャ|검색|관리|поиск|менеджер|\b(e ?mail|phone|số điện thoại)\b(?! pass).*(pass ?word|mật khẩu)|^\W*(user ?name|name|title|length)\b(?! pass)|pass ?(word|phrase)\W*(e ?mail|name|title|length|strength|policy|rules?|type|reset|recovery|help|expir\w*|age|history|score|count|url|link)\b/i;
    const pinWords = /^((enter|your|my|the|current|new|old|confirm|verify|repeat|re ?enter|re ?type|user|login|account|access|customer|member|wallet|sim|nhập|mã|código|txt|input|\d|digit)\W*)*pin( (code|number|no|num)|no|num)?(\W|\d|digits?|confirm(ation)?|again|input|field)*$/i;
    const pinShown = /\bPIN\b(?! (to|this|it|on|board|title|name|message|post)\b)/;
    const judged = new Map();
    const passwordNamed = (el) => {
      if (!['text', 'tel', 'number'].includes(typeOf(el))) return false;
      if (!judged.has(el)) judged.set(el, !code(el) && !payment(el) && namesOf(el).some((name) => /^((user|login|j|my) )?(pass|pw)\d?$/i.test(name) || (passwordWords.test(name) && !aboutPassword.test(name))
        || ((pinWords.test(name) || (pinShown.test(name) && /[a-z]/.test(name))) && !postalPin(el))));
      return judged.get(el);
    };
    // Dots drawn by the page's own style; those of our own picture don't count.
    const dotted = (el) => {
      if ((globalThis.__zeronMasked || []).some(([x]) => x === el)) return false;
      const style = el.ownerDocument.defaultView?.getComputedStyle(el);
      if (!style || (['', 'none'].includes(style.getPropertyValue('-webkit-text-security')) && !/text-security|password/i.test(style.fontFamily))) return false;
      seen.add(el);
      return true;
    };
    const password = (el) => !!el && el.tagName === 'INPUT' && (typeOf(el) === 'password' || seen.has(el) || tokens(el).some((t) => t === 'current-password' || t === 'new-password') || dotted(el) || passwordNamed(el));
    const sensitive = (el) => password(el) || code(el);
    const payment = (el) => {
      if (!el || !el.getAttribute) return false;
      if (tokens(el).some((t) => t.startsWith('cc-'))) return true;
      if (code(el) || searchNamed(el)) return false;
      const words = wordsOf(el);
      return paymentWords.test(words) || namesOf(el).some(bareCard) || (cardSample(el) && !/gift|voucher|serial|licen[cs]e|activation|product/i.test(words));
    };
    const filled = globalThis.__zeronFilled;
    const covered = (el) => sensitive(el) || payment(el) || !!(filled && filled.has(el));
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
      return out({href: address(location), frames, clean: !unreached && !globalThis.__zeronRestored});
    }
    if (request.action === 'mask') {
      if (globalThis.__zeronRestored) throw new Error("This page was restored from history, so its frames cannot be counted and no screenshot was taken; reload it first, or use state instead.");
      const {frames, unreached} = unreadable();
      if (unreached) throw new Error("This page has a frame the screenshot cannot read (another site's frame, an object or embed), so no screenshot was taken; use state instead.");
      const saved = [];
      const shows = (text) => cover(String(text)).includes(1);
      if (filled) for (const {doc} of docs) for (const root of roots(doc)) {
        const text = root === doc ? doc.body?.innerText || '' : [...root.children].map((x) => x.innerText || '').join('\n');
        if (shows(text) || [...root.querySelectorAll('input,textarea')].some((x) => !covered(x) && !typedHere(x) && shows(x.value))) throw new Error('This page shows what the person filled in, or text or a number that could be it, so no screenshot was taken; use state instead, or reload the page once the sign-in is done.');
      }
      for (const {doc} of docs) for (const root of roots(doc)) for (const el of root.querySelectorAll('input')) {
        if (!covered(el)) continue;
        saved.push([el, el.style.getPropertyValue('-webkit-text-security'), el.style.getPropertyPriority('-webkit-text-security')]);
        el.style.setProperty('-webkit-text-security', 'disc', 'important');
      }
      globalThis.__zeronMasked = saved;
      for (const [el] of saved) {
        if (el.ownerDocument.defaultView.getComputedStyle(el).getPropertyValue('-webkit-text-security') !== 'disc') throw new Error('A password field could not be masked; no screenshot was taken.');
      }
      return out({href: address(location), masked: saved.length, frames});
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
            const tag = el.tagName.toLowerCase();
            const value = covered(el) ? (el.value ? '[redacted]' : '') : String((el.isContentEditable && tag === 'body' ? el.innerText || '' : el.value) ?? '');
            const row = shown({ref: undefined, tag, role: el.getAttribute('role') || undefined, label: labelOf(el), type: el.type || undefined, value: value || undefined,
              disabled: el.disabled || undefined, checked: (el.type === 'checkbox' || el.type === 'radio') ? !!el.checked : undefined,
              href: tag === 'a' ? String(el.href || '') : undefined, frame: frame === null ? undefined : frame,
              editable: el.isContentEditable || undefined,
              options: tag === 'select' ? [...el.options].slice(0, 30).map((o) => ({value: o.value, text: o.text.trim(), selected: o.selected || undefined})) : undefined}, el);
            if (find && !(row.label + ' ' + (row.value || '') + ' ' + tag).toLowerCase().includes(find)) continue;
            row.ref = name(el);
            elements.set(row.ref, el);
            rows.push(row);
          }
        }
        const body = scope && scope.ownerDocument === doc ? scope : doc.body;
        if (body) texts.push((frame === null ? '' : '[frame ' + frame + ']\n') + (body.innerText || ''));
      }
      let text = hide(texts.join('\n'));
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
      return told({url: address(location), title: hide(document.title), text: page.text.slice(0, 24000), truncated: truncated || undefined, elements: page.rows,
        scope: 'Top frame, ' + frames + ' same-origin frame(s) and open shadow roots; cross-origin frames are not read.'});
    }
    if (request.action === 'changes') {
      if (!previous) {
        const prefix = request.snapshot_id.slice(0, 8);
        const names = new Map();
        const name = naming(prefix, names, 0);
        const page = survey({}, name);
        remember(page, page.elements, prefix, names, name.next);
        return told({new_page: true, title: hide(document.title), text: page.text.slice(0, 8000), elements: page.rows.slice(0, 100), truncated: page.text.length > 8000 || page.rows.length > 100 || undefined});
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
      return told({came: list(came), changed: list(changed), gone: list(gone), text: added.slice(0, 4000) || undefined, text_gone: removed.slice(0, 1000) || undefined,
        truncated: cut || undefined, nothing: !(came.length || changed.length || gone.length || added || removed) || undefined});
    }
    if (request.action === 'wait_check') {
      let met = location.href !== 'about:blank';
      if (met && request.text) {
        const want = String(request.text).toLowerCase();
        met = docs.some(({doc}) => hide(doc.body?.innerText || '').toLowerCase().includes(want));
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
      if (filled) throw new Error('evaluate is off on this page because the person signed in here through Zeron; reload the page first.');
      // Read as a bare name and never configurable, so no evaluated script can take it back.
      if (typeof __zeronScripted === 'undefined') Object.defineProperty(globalThis, '__zeronScripted', {value: true});
      const value = (0, eval)(String(request.script));
      let shown;
      try { shown = JSON.parse(JSON.stringify(value ?? null)); } catch (_) { shown = String(value); }
      return out({value: shown, world: 'isolated: the page DOM, not its JavaScript globals'});
    }
    const keepOwn = (text) => own.texts.push(String(text).replace(/\p{Cs}/gu, '\ufffd'));
    const setValue = (el, text) => {
      let proto = Object.getPrototypeOf(el);
      while (proto && !Object.getOwnPropertyDescriptor(proto, 'value')) proto = Object.getPrototypeOf(proto);
      const d = proto && Object.getOwnPropertyDescriptor(proto, 'value');
      if (d && d.set) d.set.call(el, text); else el.value = text;
    };
    const usable = (el) => visible(el) && !el.disabled && !el.readOnly;
    // A page may keep a password field out of sight; only one the person can see is filled.
    const onPage = (el) => {
      const {right, bottom} = el.getBoundingClientRect();
      const view = el.ownerDocument.defaultView;
      if (!usable(el) || right + view.scrollX <= 0 || bottom + view.scrollY <= 0 || el.closest('[aria-hidden="true"]')) return false;
      for (let up = el; up; up = up.parentElement) if (Number(view.getComputedStyle(up).opacity) < 0.1) return false;
      return true;
    };
    const scripted = () => typeof __zeronScripted !== 'undefined';
    if (filling) {
      const offer = globalThis.__zeronOffer;
      const stands = () => {
        if (scripted()) return 'scripted';
        if (!offer || offer.id !== request.offer || offer.origin !== request.origin || location.origin !== offer.origin) return 'moved';
        const kept = offer.fields.every(({el, name}) => el.isConnected && docs.some(({doc}) => doc === el.ownerDocument) && originOf(el.ownerDocument) === offer.origin && (name === 'code' ? usable(el) : onPage(el)) && (name === 'account' || sensitive(el)));
        return kept ? 'ready' : 'gone';
      };
      const letters = (text) => String(text).toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
      if (request.action === 'fill_check') {
        if (scripted() || !offer || !offer.sent || offer.id !== request.offer) return out({outcome: stands()});
        const lost = offer.sent.some(([el, text, name]) => el.isConnected && (name === 'password' ? el.value !== text : letters(el.value) !== letters(text)));
        return out({outcome: lost ? 'rejected' : 'filled'});
      }
      const fill = () => {
        const now = stands();
        if (now !== 'ready') return now;
        const values = __VALUES__;
        const typed = String(values.code || '').replace(/[\s-]/g, '');
        const boxes = offer.fields.filter(({name}) => name === 'code');
        const sent = boxes.length > 1 ? boxes.map(({el}, i) => [el, typed[i] || '', 'code'])
          : offer.fields.map(({el, name}) => [el, name === 'code' ? typed : String(values[name] || ''), name]).filter(([, text, name]) => text || name !== 'account');
        const fits = sent.length > 0 && sent.every(([el, text]) => text && (el.maxLength < 0 || text.length <= el.maxLength)) && (boxes.length < 2 || typed.length === boxes.length);
        if (!fits) return 'rejected';
        const hidden = globalThis.__zeronFilled ||= new Map();
        for (const [el, text] of sent) hidden.set(el, text);
        const secret = String(values.password || typed).trim();
        // A code's length is no secret, a password's is.
        if (/^\d{4,}$/.test(secret)) globalThis.__zeronDigits = Math.min(globalThis.__zeronDigits || Infinity, values.password ? 4 : secret.length);
        else if (secret.length >= 4) globalThis.__zeronSecrets = [...new Set([...secrets(), ...formsOf(secret)])];
        offer.sent = sent;
        // WebKit moves the focus but says nothing of it to a page that isn't the active one.
        const cue = (el, ...types) => {
          if (el.ownerDocument.hasFocus()) return;
          for (const type of types) el.dispatchEvent(new (el.ownerDocument.defaultView.FocusEvent)(type, {bubbles: type !== 'focus' && type !== 'blur', composed: true}));
        };
        globalThis.__zeronActing = true;
        try {
          for (const [el, text, name] of sent) {
            if (!el.isConnected || !(name === 'code' ? usable(el) : onPage(el)) || (name === 'password' && !password(el))) return 'gone';
            const page = el.ownerDocument.defaultView;
            el.focus();
            cue(el, 'focus', 'focusin');
            setValue(el, text);
            el.dispatchEvent(new page.InputEvent('input', {bubbles: true, composed: true, inputType: 'insertText'}));
            el.dispatchEvent(new page.Event('change', {bubbles: true}));
            if (name !== 'code' || el === sent[sent.length - 1][0]) el.blur();
            cue(el, 'blur', 'focusout');
          }
        } finally { globalThis.__zeronActing = false; }
        return 'sent';
      };
      try { return out({outcome: fill()}); } catch (_) { return out({outcome: 'rejected'}); }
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
    const fire = (type) => el.dispatchEvent(new Event(type, {bubbles: true, composed: type === 'input'}));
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
    if (request.action === 'sign_in_offer') {
      const refuse = (why) => out({refused: why});
      if (scripted()) return refuse('scripted');
      if (location.protocol !== 'https:' && !loopback(location.hostname)) return refuse('insecure');
      if (el.tagName !== 'INPUT') return refuse('not_sign_in');
      if (originOf(el.ownerDocument) !== location.origin) return refuse('frame');
      const random = () => [...crypto.getRandomValues(new Uint8Array(16))].map((n) => n.toString(16).padStart(2, '0')).join('');
      // Kept in this document alone, so an offer that is still found means the same page and the same fields.
      // `account`: the name the page already shows. The card reads it here; the answer, which is stored and synced, leaves it out.
      const give = (fields, facts, account) => {
        const offer = globalThis.__zeronOffer = {id: random(), origin: location.origin, fields, account};
        const at = el.form && Element.prototype.getAttribute.call(el.form, 'action');
        let posts = null;
        try { posts = new URL(at || '', el.ownerDocument.baseURI).origin; } catch (_) {}
        return out({offer: {id: offer.id, origin: offer.origin, fields: [...new Set(fields.map(({name}) => name))].filter((name) => !account || name !== 'account'), postsTo: posts && posts !== 'null' && posts !== offer.origin ? posts : undefined, ...facts}});
      };
      if (payment(el)) return refuse('not_sign_in');
      if (code(el)) {
        const boxes = boxesOf(el);
        const digits = boxes ? boxes.length : el.maxLength;
        return give((boxes || [el]).map((x) => ({el: x, name: 'code'})), {digits: digits >= 4 && digits <= 8 ? digits : undefined});
      }
      const all = roots(el.ownerDocument).flatMap((root) => [...root.querySelectorAll('input')]);
      const inside = (x, up) => {
        for (let now = x; now; now = now.parentNode || now.host) if (now === up) return true;
        return false;
      };
      const searches = (x) => searchNamed(x) || /search|combobox/.test(x.getAttribute('role') || '');
      const plain = (x) => ['text', 'email', 'tel'].includes(typeOf(x)) && !sensitive(x) && !payment(x) && !searches(x);
      const inputs = (() => {
        if (el.form) return all.filter((x) => x.form === el.form);
        for (let up = el.parentNode; up; up = up.parentNode || up.host) {
          const near = all.filter((x) => inside(x, up));
          if (near.some((x) => password(x) && onPage(x)) && near.some((x) => plain(x) && onPage(x))) return near;
        }
        return [el];
      })();
      const passwords = inputs.filter((x) => password(x) && !payment(x) && onPage(x));
      if (passwords.length > 1 || passwords.some((x) => tokens(x).includes('new-password'))) return refuse('new_password');
      const secret = passwords[0];
      const able = inputs.filter((x) => plain(x) && onPage(x));
      const named = (x) => tokens(x).some((t) => t === 'username' || t === 'email');
      const worded = (x) => typeOf(x) === 'email' || /user|log.?in|e.?mail|account|phone|mobile|\bid\b|benutzer|konto|identifiant|usu[aá]rio|correo|t[aà]i kho[aả]n|アカウント|メール|账号|帳號|계정|아이디/i.test(wordsOf(x));
      const above = secret ? able.filter((x) => all.indexOf(x) < all.indexOf(secret)) : [];
      const fixed = inputs.find((x) => tokens(x).includes('username') && !onPage(x));
      const account = able.find(named) || able.find(worded) || (fixed ? undefined : above[above.length - 1]);
      if (el !== secret && el !== account) return refuse('not_sign_in');
      const told = account || fixed;
      const name = secret && told && !(filled && filled.has(told)) && /^\S{1,80}$/.test(told.value) ? told.value : undefined;
      return give([account && {el: account, name: 'account'}, secret && {el: secret, name: 'password'}].filter(Boolean), {}, name);
    }
    if (request.action === 'type') {
      if (payment(el)) return refusePayment();
      if (el.readOnly) throw new Error('Element is read-only.');
      if (sensitive(el)) return out({needs: {kind: 'sign_in', origin: originOf(el.ownerDocument), url: hideUrl(noQuery(el.ownerDocument.location))}});
      keepOwn(request.text);
      if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
        setValue(el, request.text);
        own.fields.set(el, el.value);
      } else if (el.isContentEditable) el.textContent = request.text;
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
      if (!option) throw new Error('No option matches ' + JSON.stringify(want) + '; options are ' + JSON.stringify(options.slice(0, 30).map((o) => hide(o.text.trim()))));
      if (option.disabled) throw new Error('That option is disabled.');
      el.value = option.value;
      option.selected = true;
      fire('input'); fire('change');
      return done({selected: {value: hide(option.value), text: hide(option.text.trim())}});
    }
    if (request.action === 'press') {
      const key = String(request.key);
      const target = el;
      const focused = () => {
        let now = target.ownerDocument.activeElement;
        while (now?.shadowRoot?.activeElement) now = now.shadowRoot.activeElement;
        return now;
      };
      const refused = () => {
        for (const now of [target, focused()]) {
          if (payment(now)) return refusePayment();
          // A scripted Enter or Tab puts no text in the field.
          if (key.length > 1 || !sensitive(now)) continue;
          return out({needs: {kind: 'sign_in', origin: originOf(now.ownerDocument), url: hideUrl(noQuery(now.ownerDocument.location))}});
        }
        return null;
      };
      const before = refused();
      if (before) return before;
      target.focus?.();
      const after = refused();
      if (after) return after;
      const named = {Enter: 13, Tab: 9, Escape: 27, Backspace: 8, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Delete: 46};
      const keyCode = named[key] ?? (key.length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
      const init = {key, code: key.length === 1 ? 'Key' + key.toUpperCase() : key, keyCode, which: keyCode, bubbles: true, cancelable: true, composed: true};
      if (key.length === 1) {
        own.keys ??= own.texts.push('') - 1;
        own.texts[own.keys] += key;
        own.read = Math.min(own.read || 0, own.keys);
      }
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
        keepOwn(f.name);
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
