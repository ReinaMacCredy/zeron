// Eases a page written for the desktop's column onto a phone. A page with nothing past the edge and no
// column a word wide is left alone, and a change stays only where it leaves fewer of those.
(function () {
  var D = document, R = D.documentElement;
  // Wider than this the page has the room its author checked it at.
  var WIDE = 640, LEAST_ZOOM = 0.48, BUDGET = 300;
  var changed = [], width = 0, until = 0;

  function css(e) { return getComputedStyle(e); }
  function box(e) { return e.getBoundingClientRect(); }
  function within(e) { return [e].concat([].slice.call(e.querySelectorAll("*"))); }
  function flows(e) { return !/absolute|fixed/.test(css(e).position); }
  function seen(e) {
    return !e.checkVisibility || e.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  }
  function cut(e) {
    for (var p = e.parentElement; p && p !== D.body; p = p.parentElement) if (css(p).overflowX !== "visible") return true;
    return false;
  }

  function wordy(e) {
    var own = "";
    for (var n = e.firstChild; n; n = n.nextSibling) if (n.nodeType === 3) own += n.data;
    own = own.trim();
    if (own.length < 14 || !/\s/.test(own)) return false;
    var s = css(e);
    if (s.display === "inline" || !seen(e)) return false;
    var range = D.createRange();
    range.selectNodeContents(e);
    var lines = Math.round(box(range).height / (parseFloat(s.lineHeight) || parseFloat(s.fontSize) * 1.4 || 20));
    return lines >= 4 && e.textContent.trim().replace(/\s+/g, " ").length / lines < 9;
  }
  function faults(root) {
    var edge = R.clientWidth + 2;
    return within(root).filter(function (e) {
      if (e.ownerSVGElement || /^(SCRIPT|STYLE|TEMPLATE|BR|OPTION)$/.test(e.tagName)) return false;
      var r = box(e);
      if (r.right > edge && r.width > 1 && !cut(e) && seen(e)) return true;
      return r.height >= 40 && wordy(e);
    }).length;
  }
  // Boxes of a set height that hold more than they show: a change that adds one covers something.
  function spills(e) {
    for (var p = e.parentElement, all = within(e); p && p !== R; p = p.parentElement) all.push(p);
    return all.filter(function (b) {
      return b.clientHeight > 0 && b.scrollHeight > b.clientHeight + 6 && css(b).display !== "inline";
    }).length;
  }

  function put(e, rules) {
    return Object.keys(rules).map(function (name) {
      var was = [e, name, e.style.getPropertyValue(name), e.style.getPropertyPriority(name)];
      e.style.setProperty(name, rules[name], "important");
      return was;
    });
  }
  function undo(list) {
    list.reverse().forEach(function (w) { w[0].style.setProperty(w[1], w[2], w[3]); });
  }
  // The faults left in `root` once `parts` are applied, or `now` with them taken back.
  function attempt(root, now, parts) {
    var full = spills(root), did = [];
    parts.forEach(function (p) { did = did.concat(put(p[0], p[1])); });
    var left = faults(root);
    if (left < now && spills(root) <= full) {
      changed = changed.concat(did);
      return left;
    }
    undo(did);
    return now;
  }

  function beside(e) {
    if (!/flex|grid/.test(css(e).display)) return 0;
    var kids = [].filter.call(e.children, function (c) { return c.getClientRects().length && flows(c); });
    if (!kids.length) return 0;
    var first = box(kids[0]);
    return kids.filter(function (c) { return box(c).top < first.bottom && box(c).bottom > first.top; }).length;
  }
  function wrap(e, now) {
    return /flex/.test(css(e).display) ? attempt(e, now, [[e, { "flex-wrap": "wrap" }]]) : now;
  }
  function stack(e, now) {
    var one = { display: "grid", "grid-template": "none / minmax(0,1fr)", "grid-auto-flow": "row" };
    return attempt(e, now, [[e, one]].concat([].filter.call(e.children, flows).map(function (c) {
      return [c, { "grid-area": "auto", "max-width": "100%", "min-width": "0" }];
    })));
  }
  function room(e) {
    var p = e.parentElement, s = css(p);
    return Math.min(p.clientWidth - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight), R.clientWidth - Math.max(0, box(e).left));
  }
  // Laid out at a width it reads at and drawn smaller, as a picture of a window is.
  function shrink(e, now, least) {
    var have = room(e), need = Math.ceil(Math.max(e.scrollWidth, box(e).width));
    if (have < R.clientWidth * 0.6) return now;
    var tries = [need, 480, 600, 736].filter(function (w) { return w > have + 1 && have / w >= least; });
    tries.sort(function (a, b) { return a - b; });
    for (var i = 0, left = now; i < tries.length && left === now; i++) {
      left = attempt(e, now, [[e, {
        "box-sizing": "border-box", width: tries[i] + "px", "min-width": "0", "max-width": "none", zoom: (have / tries[i]).toFixed(4),
      }]]);
    }
    return left;
  }

  function ease(e) {
    var n = faults(e);
    if (!n || performance.now() > until) return;
    var row = beside(e), body = e === D.body;
    if (!body && (box(e).height < 64 || row > 4 || e.tagName === "TABLE")) n = shrink(e, n, 0.86);
    var was = n;
    if (n && row > 1) {
      n = wrap(e, n);
      if (n === was && row < 5) n = stack(e, n);
      if (n === was && !body) n = shrink(e, n, LEAST_ZOOM);
    } else if (n && !body && (/^(TABLE|PRE|svg)$/.test(e.tagName) || box(e).width > room(e) + 2)) {
      n = attempt(e, n, [[e, { "max-width": "100%", "min-width": "0" }]]);
      if (n) n = shrink(e, n, LEAST_ZOOM);
    }
    if (!n) return;
    [].forEach.call(e.children, ease);
    n = faults(e);
    if (n && !body) shrink(e, n, LEAST_ZOOM);
  }

  function fit() {
    if (!D.body || !R.clientWidth) return;
    if (width !== R.clientWidth) {
      undo(changed);
      changed = [];
      width = R.clientWidth;
    }
    if (width > WIDE) return;
    until = performance.now() + BUDGET;
    ease(D.body);
  }

  D.addEventListener("DOMContentLoaded", function () {
    // Without a scale iOS draws a page that runs past the edge smaller as a whole, in a frame sized for it unscaled.
    [].forEach.call(D.querySelectorAll('meta[name="viewport" i]'), function (m) {
      m.setAttribute("content", "width=device-width, initial-scale=1");
    });
    fit();
    if (D.fonts) D.fonts.ready.then(fit);
  });
  addEventListener("load", fit);
  addEventListener("resize", function () { if (R.clientWidth !== width) fit(); });
  // What a press shows is laid out by then.
  addEventListener("click", function () { setTimeout(fit, 350); }, true);
})();
