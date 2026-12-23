// The browser tab's page script (automation_script.luau) in a real WebKit page with no window on screen:
// what it hides, what it offers to sign in with, and what a fill does. macOS only, no cargo:
//   swift scripts/tests/sign_in_page.swift [name filter]
import AppKit
import WebKit

let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
func pageScript(_ name: String) -> String {
    let path = root.appendingPathComponent("apps/zgx/ui/screens/panel/\(name).luau")
    let text = try! String(contentsOf: path, encoding: .utf8)
    let from = text.range(of: "[==[")!.upperBound
    return String(text[from..<text.range(of: "]==]")!.lowerBound])
}

final class Page: NSObject, WKNavigationDelegate {
    let web: WKWebView
    let world = WKContentWorld.world(name: "zgx")
    let script = pageScript("automation_script")
    var loaded = false
    var refs = 0

    override init() {
        let setup = WKWebViewConfiguration()
        setup.websiteDataStore = .nonPersistent()
        let bridge = "window.zgx = {postMessage: (m) => (globalThis.heard ||= []).push(m.kind)};"
        for source in [bridge, pageScript("person_script"), pageScript("diag_script")] {
            setup.userContentController.addUserScript(WKUserScript(source: source, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: world))
        }
        web = WKWebView(frame: NSRect(x: 0, y: 0, width: 900, height: 700), configuration: setup)
        super.init()
        web.navigationDelegate = self
    }

    func webView(_: WKWebView, didFinish _: WKNavigation!) { loaded = true }

    func spin(_ until: () -> Bool) {
        let end = Date().addingTimeInterval(10)
        while !until(), Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.005)) }
        precondition(until(), "the page did not answer in 10 s")
    }

    func open(_ html: String, at url: String = "https://shop.example/sign-in?token=q1#frag") {
        loaded = false
        web.loadHTMLString("<!doctype html><body>" + html, baseURL: URL(string: url))
        spin { loaded }
    }

    func eval(_ source: String, _ world: WKContentWorld) -> Any? {
        var answer: Result<Any, Error>?
        web.evaluateJavaScript(source, in: nil, in: world) { answer = $0 }
        spin { answer != nil }
        switch answer! {
        case .success(let value): return value
        case .failure(let error): return "FAILED \(error)"
        }
    }

    func js(_ source: String) -> String { String(describing: eval("String(" + source + ")", .page) ?? "nil") }

    func json(_ value: Any) -> String {
        String(data: try! JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed]), encoding: .utf8)!
    }

    @discardableResult
    func act(_ action: String, _ more: [String: Any] = [:], values: [String: String]? = nil) -> [String: Any] {
        refs += 1
        var request: [String: Any] = ["action": action, "snapshot_id": String(format: "%08x", refs), "origins": ["https://shop.example"], "sign_in": [String]()]
        request.merge(more) { $1 }
        var source = script.replacingOccurrences(of: "__REQUEST__", with: json(request))
        if let values { source = source.replacingOccurrences(of: "__VALUES__", with: json(values)) }
        guard let text = eval(source, world) as? String, let read = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else {
            return ["error": "no JSON"]
        }
        return read
    }

    func ref(_ label: String) -> String {
        let rows = act("state")["elements"] as? [[String: Any]] ?? []
        return rows.first { $0["label"] as? String == label }?["ref"] as? String ?? "none"
    }

    func value(_ label: String) -> String? {
        let rows = act("state")["elements"] as? [[String: Any]] ?? []
        return rows.first { $0["label"] as? String == label }?["value"] as? String
    }

    func offer(_ label: String) -> [String: Any] {
        let answer = act("sign_in_offer", ["ref": ref(label)])
        return answer["offer"] as? [String: Any] ?? answer
    }

    func fill(_ offer: [String: Any], _ values: [String: String]) -> String {
        outcome("fill", offer, values)
    }

    func check(_ offer: [String: Any]) -> String { outcome("fill_check", offer, nil) }

    private func outcome(_ action: String, _ offer: [String: Any], _ values: [String: String]?) -> String {
        act(action, ["offer": offer["id"] ?? "none", "origin": offer["origin"] ?? "none"], values: values)["outcome"] as? String ?? "no outcome"
    }
}

var failures = 0, checks = 0, ran = 0
func same<T: Equatable>(_ got: T, _ want: T, _ what: String, line: Int = #line) {
    checks += 1
    if got != want { failures += 1; print("  FAIL line \(line): \(what): got \(got), want \(want)") }
}
func holds(_ ok: Bool, _ what: String, line: Int = #line) { same(ok, true, what, line: line) }
func dump(_ value: [String: Any]) -> String { String(data: try! JSONSerialization.data(withJSONObject: value), encoding: .utf8)! }

let form = """
<form action="/session"><label>Email <input name="email" autocomplete="username"></label>
<label>Password <input name="pass" type="password"></label><button type="button" onclick="pass.type='text'">Show</button></form><p id="said"></p>
<script>const pass = document.querySelector('[name=pass]'), email = document.querySelector('[name=email]');</script>
"""
let secret = " hunter2 \"x\" "

let tests: [(String, (Page) -> Void)] = [
    ("a field that was a password stays hidden when the site shows it", { page in
        page.open(form)
        _ = page.js("pass.value = 'typed-by-hand'")
        page.act("click", ["ref": page.ref("Show")])
        same(page.js("pass.type"), "text", "the site shows it")
        same(page.value("Password"), "[redacted]", "state")
        same(page.act("mask")["masked"] as? Int, 1, "the picture covers it")
        page.act("unmask")
        holds((page.act("type", ["ref": page.ref("Password"), "text": "x"])["needs"] as? [String: Any])?["kind"] as? String == "sign_in", "typing still asks")
    }),
    ("a page address leaves without its query", { page in
        page.open(form)
        for action in ["state", "drain"] { same(page.act(action)["url"] as? String, "https://shop.example/sign-in", action) }
        same(page.act("mask")["href"] as? String, "https://shop.example/sign-in", "mask")
        same(page.act("unmask")["href"] as? String, "https://shop.example/sign-in", "unmask")
        same((page.act("state", ["origins": [String]()])["needs"] as? [String: Any])?["url"] as? String, "https://shop.example/sign-in", "a site not allowed yet")
    }),
    ("a one-time code is told from a card, a password and an ordinary code", { page in
        let fields: [(String, String)] = [
            ("code", "<input aria-label='F' autocomplete='one-time-code'>"),
            ("code", "<label>F <input name='verificationCode'></label>"),
            ("code", "<label>F <input name='otp' maxlength='6' inputmode='numeric'></label>"),
            ("code", "<input aria-label='F' name='login_code' maxlength='6'>"),
            ("code", "<input aria-label='F' placeholder='Security code' maxlength='6'>"),
            ("code", "<input aria-label='F' placeholder='Security code' autocomplete='one-time-code'>"),
            ("code", "<input aria-label='F' placeholder='Enter the 6-digit code (expires in 5 min)'>"),
            ("code", "<input aria-label='F' placeholder='Mã xác thực' maxlength='6'>"),
            ("code", "<input aria-label='F' name='code' inputmode='numeric'>"),
            ("payment", "<form><input name='cardnumber'><input aria-label='F' placeholder='Security code' maxlength='6'></form>"),
            ("payment", "<input aria-label='F' placeholder='Security code' maxlength='4'>"),
            ("payment", "<input aria-label='F' name='cvc' placeholder='Security code'>"),
            ("payment", "<input aria-label='F' autocomplete='cc-csc'>"),
            ("plain", "<input aria-label='F' name='postalCode' maxlength='5' inputmode='numeric'>"),
            ("plain", "<input aria-label='F' name='promo_code' maxlength='8'>"),
            ("plain", "<input aria-label='F' name='country-code' maxlength='4'>"),
            ("plain", "<input aria-label='F' name='code'>"),
            ("plain", "<input aria-label='F' name='footprint' maxlength='6'>"),
        ]
        for (want, html) in fields {
            page.open(html)
            let label = html.contains("<label>") ? "F" : "F"
            let answer = page.act("type", ["ref": page.ref(label), "text": "12"])
            let got = answer["needs"] != nil ? "code" : (answer["error"] as? String ?? "").contains("payment field") ? "payment" : answer["effect"] != nil ? "plain" : dump(answer)
            same(got, want, html)
        }
    }),
    ("split code boxes are one field, filled a digit each", { page in
        let boxes = (1...6).map { "<div><input aria-label='Digit \($0)' maxlength='1'></div>" }.joined()
        page.open("<div>\(boxes)</div><script>const all=[...document.querySelectorAll('input')];all.forEach((x,i)=>x.addEventListener('input',()=>all[i+1]&&all[i+1].focus()))</script>")
        let offer = page.offer("Digit 3")
        same(offer["fields"] as? [String], ["code"], "fields")
        same(offer["digits"] as? Int, 6, "digits")
        same(page.fill(offer, ["code": "12345"]), "rejected", "a digit short")
        same(page.js("all.map((x) => x.value).join('')"), "", "nothing written")
        same(page.fill(offer, ["code": "123 456"]), "sent", "fill")
        same(page.js("all.map((x) => x.value).join('')"), "123456", "one digit each")
        same(page.check(offer), "filled", "check")
        same(page.value("Digit 1"), "[redacted]", "state")
    }),
    ("an account and a password go in exactly as typed, and stay hidden wherever the page repeats them", { page in
        page.open(form + """
        <script>const log=[];for (const x of [email,pass]) for (const t of ['focus','input','change','blur']) x.addEventListener(t,(e)=>log.push(x.name+'.'+t));
        pass.addEventListener('input',()=>{document.title='T '+pass.value;said.textContent='You typed '+pass.value+' ok';console.error('value '+pass.value);});</script>
        """)
        let offer = page.offer("Password")
        same(offer["fields"] as? [String], ["account", "password"], "fields")
        same(offer["origin"] as? String, "https://shop.example", "origin")
        same(page.check(offer), "ready", "still there while the card is open")
        same(page.fill(offer, ["account": "you@shop.example", "password": secret]), "sent", "fill")
        same(page.check(offer), "filled", "check")
        same(page.js("pass.value"), secret, "not trimmed")
        same(page.js("email.value"), "you@shop.example", "account")
        same(page.js("log.join()"), "email.focus,email.input,email.change,email.blur,pass.focus,pass.input,pass.change,pass.blur", "events")
        let state = dump(page.act("state"))
        holds(!state.contains("hunter2"), "state: \(state)")
        holds(state.contains("You typed [redacted] ok"), "the page's text keeps its place")
        holds(!state.contains("you@shop.example"), "the account the person typed")
        holds(!dump(page.act("drain")).contains("hunter2"), "console")
        holds((page.act("state", ["find": "hunter2"])["elements"] as? [Any])?.isEmpty == true, "find is no oracle")
        same(page.act("state", ["find": "hunter2"])["text"] as? String, "", "find in the text")
        same(page.act("wait_check", ["text": "hunter2"])["met"] as? Bool, false, "wait is no oracle")
        holds((page.act("mask")["error"] as? String ?? "").contains("no screenshot"), "no picture while the page shows it")
        _ = page.js("said.textContent = ''")
        same(page.act("mask")["masked"] as? Int, 2, "both fields covered")
        page.act("unmask")
        page.act("click", ["ref": page.ref("Show")])
        same(page.value("Password"), "[redacted]", "shown by the site")
        same(String(describing: page.eval("String(globalThis.heard || '')", page.world)!), "", "not read as the person taking over")
    }),
    ("a fill goes only to the document, origin and fields that were offered", { page in
        page.open(form)
        var offer = page.offer("Password")
        page.open(form)
        same(page.check(offer), "moved", "a new document, asked")
        same(page.fill(offer, ["password": secret]), "moved", "a new document")
        same(page.js("pass.value"), "", "nothing written")
        offer = page.offer("Password")
        page.open(form, at: "https://evil.example/sign-in")
        same(page.fill(offer, ["password": secret]), "moved", "another site")
        page.open(form)
        offer = page.offer("Password")
        same(page.act("fill", ["offer": offer["id"]!, "origin": "https://evil.example"], values: ["password": secret])["outcome"] as? String, "moved", "another origin on the card")
        _ = page.js("history.pushState({}, '', '/other')")
        same(page.check(offer), "ready", "an address change inside the page")
        _ = page.js("pass.outerHTML = pass.outerHTML")
        same(page.fill(offer, ["password": secret]), "gone", "the field was replaced")
    }),
    ("a page that swaps the password field while the account goes in gets no password", { page in
        page.open(form + "<script>email.addEventListener('input',()=>{pass.outerHTML='<input name=p2 id=p2>'})</script>")
        let offer = page.offer("Password")
        same(page.fill(offer, ["account": "you", "password": secret]), "gone", "fill")
        same(page.js("p2.value"), "", "the new field")
    }),
    ("a form that puts its own value back, or takes fewer characters, is told apart", { page in
        page.open(form + "<script>pass.addEventListener('input',()=>setTimeout(()=>{pass.value=''}))</script>")
        let offer = page.offer("Password")
        same(page.fill(offer, ["password": secret]), "sent", "fill")
        _ = page.js("1")
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        same(page.check(offer), "rejected", "check")
        page.open(form + """
        <script>const own=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');let tracked='',state='';
        Object.defineProperty(pass,'value',{configurable:true,get(){return own.get.call(this)},set(v){tracked=v;own.set.call(this,v)}});
        pass.addEventListener('input',()=>{const now=own.get.call(pass);if(now!==tracked){tracked=now;state=now}setTimeout(()=>own.set.call(pass,state))})</script>
        """)
        let kept = page.offer("Password")
        same(page.fill(kept, ["password": secret]), "sent", "a form that tracks its field as React does")
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        same(page.check(kept), "filled", "and takes the value as typed")
        page.open("<input type='password' aria-label='Password' maxlength='4'>")
        same(page.fill(page.offer("Password"), ["password": "12345"]), "rejected", "too long")
        same(page.js("document.querySelector('input').value"), "", "nothing written")
    }),
    ("evaluate and a sign-in never share a document", { page in
        page.open(form)
        same(page.act("evaluate", ["script": "1 + 1"])["value"] as? Int, 2, "evaluate")
        same(page.act("sign_in_offer", ["ref": page.ref("Password")])["refused"] as? String, "scripted", "no card after it")
        let undo = """
        try { delete globalThis.__zeronScripted } catch (_) {}
        try { globalThis.__zeronScripted = undefined } catch (_) {}
        try { Object.defineProperty(globalThis, '__zeronScripted', {value: undefined}) } catch (_) {}
        globalThis.globalThis = {__zeronOffer: null};
        setTimeout('var __zeronScripted; let __zeronScripted2 = 1');
        1
        """
        page.act("evaluate", ["script": undo])
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        same(page.act("fill", ["offer": "x", "origin": "https://shop.example"], values: ["password": secret])["outcome"] as? String, "scripted", "it cannot be taken back")
        page.open(form)
        page.act("evaluate", ["script": "JSON.stringify = () => '{\"outcome\":\"ready\"}'; 1"])
        page.act("fill", ["offer": "x", "origin": "https://shop.example"], values: ["password": secret])
        same(page.js("pass.value"), "", "nothing written though the page lies about it, which is why the app keeps its own record")
        page.open(form)
        let offer = page.offer("Password")
        page.act("evaluate", ["script": "1"])
        same(page.fill(offer, ["password": secret]), "scripted", "evaluate while the card is open")
        same(page.js("pass.value"), "", "nothing written")
        page.open(form)
        same(page.fill(page.offer("Password"), ["password": secret]), "sent", "a fresh page")
        _ = page.js("pass.value = ''; history.pushState({}, '', '/app')")
        holds((page.act("evaluate", ["script": "1"])["error"] as? String ?? "").contains("reload"), "evaluate after a fill, though the address changed and the field is empty")
        page.open("<p>next</p>")
        same(page.act("evaluate", ["script": "1"])["value"] as? Int, 1, "a new document")
    }),
    ("what is not a sign-in gets no card", { page in
        page.open("<form><input type='password' aria-label='A'><input type='password' aria-label='B'></form>")
        same(page.offer("A")["refused"] as? String, "new_password", "two passwords")
        page.open("<input type='password' aria-label='A' autocomplete='new-password'>")
        same(page.offer("A")["refused"] as? String, "new_password", "a new password")
        page.open("<form><input type='email' aria-label='Email'><div style='position:absolute;left:-999px'><input type='password' aria-label='Password'></div><input type='submit' aria-label='Next'></form>")
        same(page.offer("Email")["fields"] as? [String], ["account"], "a password field kept out of sight is not asked for")
        same(page.offer("Password")["refused"] as? String, "not_sign_in", "nor offered itself")
        same(page.offer("Next")["refused"] as? String, "not_sign_in", "a button")
        page.open("<input aria-label='First name'>")
        same(page.offer("First name")["refused"] as? String, "not_sign_in", "an ordinary field")
        page.open(form, at: "http://shop.example/")
        same(page.act("sign_in_offer", ["ref": (page.act("state", ["origins": ["http://shop.example"]])["elements"] as! [[String: Any]])[1]["ref"]!, "origins": ["http://shop.example"]])["refused"] as? String, "insecure", "http")
        page.open(form, at: "http://localhost:3000/")
        same(page.offer("Password")["origin"] as? String, "http://localhost:3000", "localhost")
    }),
    ("the account is found on its own page, without a form, and past a search box", { page in
        page.open("<input type='email' aria-label='Email'><button>Next</button>")
        same(page.offer("Email")["fields"] as? [String], ["account"], "a page for the account alone")
        page.open("<input aria-label='Search shop'><div><div><input aria-label='Who'></div><input type='password' aria-label='Password'></div>")
        var offer = page.offer("Password")
        same(offer["fields"] as? [String], ["account", "password"], "no form")
        same(page.fill(offer, ["account": "you", "password": secret]), "sent", "fill")
        same(page.js("[...document.querySelectorAll('input')].map((x) => x.value).join('|')"), "|you|" + secret, "the search box is left alone")
        page.open("<input aria-label='Search shop'><input type='password' aria-label='Password'>")
        same(page.offer("Password")["fields"] as? [String], ["password"], "only a search box beside it")
        page.open("<form action='https://pay.example/x'><input name='elements'><input name='action' autocomplete='username' value='you@shop.example' readonly><input name='getAttribute' type='password' aria-label='Password'></form>")
        offer = page.offer("Password")
        same(offer["account"] as? String, "you@shop.example", "the name the page shows")
        same(offer["postsTo"] as? String, "https://pay.example", "where the form goes")
    }),
    ("open shadow roots and frames of the same site", { page in
        page.open("<div id='host'></div><script>const r=host.attachShadow({mode:'open'});r.innerHTML='<input aria-label=User name=user><input type=password aria-label=Password>';let heard=0;document.addEventListener('input',()=>heard++)</script>")
        var offer = page.offer("Password")
        same(page.fill(offer, ["account": "you", "password": secret]), "sent", "shadow root")
        same(page.js("r.querySelector('[type=password]').value + heard"), secret + "2", "heard outside it")
        same(page.check(offer), "filled", "check")
        page.open("<main><p id=a></p><p id=b></p></main><script>a.attachShadow({mode:'open'}).innerHTML='<input aria-label=User name=username>';b.attachShadow({mode:'open'}).innerHTML='<input type=password aria-label=Password>'</script>")
        for label in ["User", "Password"] { same(page.offer(label)["fields"] as? [String], ["account", "password"], "a shadow root for each field, from \(label)") }
        page.open("<iframe srcdoc=\"<input type='password' aria-label='Password'>\" width=300 height=100></iframe>")
        offer = page.offer("Password")
        same(offer["origin"] as? String, "https://shop.example", "a srcdoc frame is the page's own site")
        same(page.fill(offer, ["password": secret]), "sent", "frame")
        same(page.js("frames[0].document.querySelector('input').value"), secret, "in the frame")
    }),
    ("Enter reaches a password field, a letter asks first", { page in
        page.open("<form onsubmit='window.sent=1;return false'><input type='password' aria-label='Password'></form>")
        same((page.act("press", ["ref": page.ref("Password"), "key": "a"])["needs"] as? [String: Any])?["kind"] as? String, "sign_in", "a letter")
        same(page.act("press", ["ref": page.ref("Password"), "key": "Enter"])["default_action"] as? String, "submitted the form", "Enter")
        same(page.js("window.sent"), "1", "submitted")
    }),
]

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let only = CommandLine.arguments.dropFirst().first
for (name, test) in tests where only == nil || name.contains(only!) {
    ran += 1
    let before = failures
    test(Page())
    print(failures == before ? "ok    \(name)" : "FAIL  \(name)")
}
print("\(ran) tests, \(checks) checks, \(failures) failed")
exit(failures == 0 && ran > 0 ? 0 : 1)
