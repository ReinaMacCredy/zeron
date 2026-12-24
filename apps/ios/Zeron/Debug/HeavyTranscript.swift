#if DEBUG
import CoreText
import UIKit

/// `-lab -heavy [messages]`: a transcript the shape of a long agent chat, for measurements. Its text rows are the
/// engine's; tool groups and page cards, which the debug input can't take, are laid out here and put between them.
final class HeavyTranscript: @unchecked Sendable {
    let entries: [DebugEntry]
    private let turns: Int
    private let queue = DispatchQueue(label: "sh.zeron.lab.heavy", qos: .userInitiated)
    private var group = 0
    private(set) var lines = 0
    private var pen = [UInt64: RowDisplay]()

    private static let scale: Float = 1.125
    private static let label = StyleDesc(id: 60_001, face: .sansMedium, size: 14.6, ligatures: true)
    private static let detail = StyleDesc(id: 60_002, face: .mono, size: 13, ligatures: false)
    static let styles = [label, detail]

    static func asked() -> HeavyTranscript? {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "-heavy") else { return nil }
        return HeavyTranscript(messages: i + 1 < args.count ? Int(args[i + 1]) ?? 272 : 272)
    }

    // The measured chat: 272 messages, 421 texts, 4506 tool calls, 41 pages, 36 chat links.
    init(messages: Int) {
        turns = messages / 2
        entries = (0..<messages / 2).flatMap { t -> [DebugEntry] in
            let link = Self.falls(36, of: 136, on: t % 136) ? " It went on in [the other thread](zeron-chat://open?id=lab-\(t))." : ""
            let texts = (0..<(t % 10 == 0 ? 4 : 3)).map { "\(Self.prose[(t + $0) % Self.prose.count])\($0 == 0 ? link : "")" }
            return [
                DebugEntry(id: "u\(t)", user: true, text: "Step \(t): go on with the next part of the plan.", streaming: false),
                DebugEntry(id: "a\(t)", user: false, text: texts.joined(separator: "\n\n"), streaming: false),
            ]
        }
    }

    private static func falls(_ count: Int, of total: Int, on i: Int) -> Bool {
        (i + 1) * count / total > i * count / total
    }

    private static let prose = [
        "The reader keeps one copy of the list and hands out rows from it. A row that did not change keeps its place, so nothing has to be measured twice.",
        "Two checks failed on the first run. Both waited for a **timer** that the new code no longer starts, so they now wait for the event itself.",
        "Next comes the writer. It takes the `lock` once per batch, not once per line, and leaves the order of the lines as it was.",
        "- the cache is dropped when the width changes\n- a row's height is kept with its version\n- the last row is always laid out again",
        "```swift\nlet rows = frame.rows(in: band)\nfor row in rows where row.version != seen[row.key] {\n    draw(row)\n}\n```",
        "That leaves the slow path for later: it runs a few times a day, and a change there would touch three other callers.",
    ]

    /// What the last message says, word by word: the lab's own Markdown with a few links in it.
    static let stream: [String] = {
        let links = (0..<6).map { "It went on in [thread \($0)](zeron-chat://open?id=lab-s\($0)) and at [the docs](https://example.com/docs/\($0))." }.joined(separator: " ")
        return "\(links)\n\n\(layoutFixtureMarkdown())\n\n\(layoutFixtureMarkdown())".split(separator: " ", omittingEmptySubsequences: false).map(String.init)
    }()

    /// Without its motion for the pictures, which are compared with one another.
    static var page: String { LiveBench.asked("-heavystill") ? movingPage.replacingOccurrences(of: "animation:", with: "x:").components(separatedBy: "<script>")[0] : movingPage }

    private static let movingPage = """
    <style>body{margin:0;font:15px -apple-system;padding:16px}@keyframes turn{to{transform:rotate(360deg)}}
    .b{width:64px;height:64px;border-radius:14px;background:linear-gradient(90deg,#7c6cf0,#38b6a5);animation:turn 3s linear infinite}</style>
    <h3>Lab page</h3><div class="b"></div><canvas id="c" width="300" height="80"></canvas>
    <script>
    window.born=Math.random();window.ticks=[];
    function note(k){ticks.push([k,Date.now()])}
    const g=document.getElementById('c').getContext('2d');
    (function frame(){note('f');g.clearRect(0,0,300,80);for(let i=0;i<60;i++)g.fillRect(i*5,40+30*Math.sin(Date.now()/300+i/6),4,4);requestAnimationFrame(frame)})();
    setInterval(()=>note('t'),50);
    </script>
    """

    /// The running tool group: a new one, `count` calls long.
    func startGroup(lines count: Int) {
        group += 1
        lines = count
    }

    func grow() { lines += 1 }

    func merge(_ base: LayoutFrame, done: @escaping (LayoutFrame) -> Void) {
        let (group, lines) = (group, lines)
        queue.async { [self] in
            let frame = lay(base, group: group, lines: lines)
            DispatchQueue.main.async { done(frame) }
        }
    }

    private func lay(_ base: LayoutFrame, group: Int, lines: Int) -> HeavyFrame {
        var out: [HeavyFrame.Row] = []
        let width = base.width()
        var shift: Float = 0, end: Float = 0, turn = -1
        func put(_ key: UInt64, _ version: UInt64, _ kind: RowKind, _ make: () -> RowDisplay) {
            let display: RowDisplay
            if let kept = pen[key], kept.version == version, kept.width == width {
                display = kept
            } else {
                display = make()
                pen[key] = display
            }
            out.append(.init(place: RowPlacement(index: UInt32(out.count), key: key, version: version, y: end + shift, height: display.height, kind: kind), base: nil, display: display))
            shift += display.height + 10
        }
        func close(_ t: Int) {
            guard t >= 0, t < turns else { return }
            put(1 << 62 | UInt64(t), 1, .tools) { Self.tools(key: 1 << 62 | UInt64(t), version: 1, width: width, calls: 16 + t % 2, lines: 0, live: false) }
            guard Self.falls(41, of: 136, on: (t + 136 - turns % 136) % 136) else { return }
            let key: UInt64 = 1 << 62 | 1 << 32 | UInt64(t)
            put(key, 1, .html) { Self.card(key: key, turn: t, width: width) }
        }
        for i in 0..<base.rowCount() {
            guard let p = base.placement(index: i) else { continue }
            if p.kind == .user {
                close(turn)
                turn += 1
            }
            if p.kind == .working, lines > 0 {
                let key: UInt64 = 1 << 62 | 1 << 40 | UInt64(group)
                put(key, UInt64(lines), .tools) { Self.tools(key: key, version: UInt64(lines), width: width, calls: lines, lines: lines, live: true) }
            }
            out.append(.init(place: RowPlacement(index: UInt32(out.count), key: p.key, version: p.version, y: p.y + shift, height: p.height, kind: p.kind), base: i, display: nil))
            end = p.y + p.height
            if p.kind == .user, turn < turns {
                let key: UInt64 = 1 << 62 | 1 << 48 | UInt64(turn)
                put(key, 1, .tools) { Self.tools(key: key, version: 1, width: width, calls: 17, lines: 0, live: false) }
            }
        }
        return HeavyFrame(base: base, rows: out, total: base.totalHeight() + shift)
    }

    private struct Pen {
        var text = ""
        var length: UInt32 = 0
        var runs: [TextRun] = []
        var boxes: [BoxPrim] = []
        var widgets: [Widget] = []

        mutating func write(_ s: String, _ style: StyleDesc, _ color: ColorRole, x: Float, middle: Float) -> Float {
            let font = Fonts.ctFont(style.face, size: style.size)
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: s, attributes: [.font: font]))
            let width = Float(CTLineGetTypographicBounds(line, nil, nil, nil))
            let count = UInt32(s.utf16.count)
            runs.append(TextRun(start: length, len: count, x: x, baseline: (middle + style.size * 0.35).rounded(), width: width, style: style.id, color: color, decoration: .none, scroller: nil, revealMs: nil))
            text += s + "\n"
            length += count + 1
            return width
        }

        mutating func place(_ kind: WidgetKind, _ x: Float, _ y: Float, _ w: Float, _ h: Float, payload: String? = nil) {
            widgets.append(Widget(id: UInt32(widgets.count), kind: kind, x: x, y: y, w: w, h: h, payload: payload, scroller: nil))
        }

        func display(key: UInt64, version: UInt64, width: Float, height: Float) -> RowDisplay {
            RowDisplay(key: key, version: version, width: width, height: height, text: text, runs: runs, glyphs: [], boxes: boxes, links: [], scrollers: [], widgets: widgets, fades: [], copyText: "")
        }
    }

    private static let kinds: [(icon: String, label: String, detail: String)] = [
        ("tool-terminal", "Ran", "rg -n 'rows' src"),
        ("tool-document", "Read", "frame.rs"),
        ("tool-pen", "Edited", "list.swift"),
        ("tool-magnifer", "Searched", "version"),
    ]

    private static func tools(key: UInt64, version: UInt64, width: Float, calls: Int, lines: Int, live: Bool) -> RowDisplay {
        func d(_ v: Float) -> Float { v * scale }
        var pen = Pen()
        let x: Float = 18, cw = width - 36, head = d(26), row = d(32), icon = d(16), mark = d(14)
        pen.place(live ? .spinner : .chevron(expanded: false), x + d(12.5) - mark / 2, (head - mark) / 2, mark, mark)
        let said = "Ran \(calls - calls / 3) commands · read \(calls / 3) files"
        let tw = pen.write(said, label, live ? .textSecondary : .textTertiary, x: x + d(28), middle: head / 2)
        if live { pen.place(.shimmer, x + d(28), head / 2 - 10, tw, 20) }
        pen.place(.disclosure(expanded: lines > 0), x, 0, min(cw, d(28) + tw + d(12)), head)
        guard lines > 0 else { return pen.display(key: key, version: version, width: width, height: head) }
        var tops: [Float] = []
        for i in 0..<lines {
            let kind = kinds[i % kinds.count]
            let y = head + d(2) + Float(i) * row
            tops.append(y - head)
            pen.place(.icon(name: kind.icon, color: .textSecondary), x + d(32), y + (row - icon) / 2, icon, icon)
            let lw = pen.write(kind.label, label, .text, x: x + d(56), middle: y + row / 2)
            let dx = x + d(56) + lw + d(8), detail = "\(kind.detail) \(i)"
            let badge = kind.icon == "tool-document"
            if badge { pen.boxes.append(BoxPrim(x: dx, y: y + d(5), w: d(130), h: d(22), radius: d(5), style: .fill, color: .toolBadge, scroller: nil, start: nil)) }
            _ = pen.write(detail, Self.detail, .textSecondary, x: dx + (badge ? d(6) : 0), middle: y + row / 2)
            pen.place(.toolToggle(detail: key &* 1000 &+ UInt64(i), open: false), x, y, cw, row, payload: "\(kind.label) \(detail)")
            if badge { pen.place(.open(url: "zeron-file-card://open?name=frame\(i).rs", label: "Open frame.rs"), dx, y + d(5), d(130), d(22)) }
        }
        let end = head + d(2) + Float(lines) * row
        pen.place(.toolRail(trunkX: d(12.5), bend: d(6), branchEnd: d(28), rowMid: row / 2, tops: tops, heights: tops.map { _ in row }), x, head, d(56), end - head)
        return pen.display(key: key, version: version, width: width, height: end)
    }

    private static func card(key: UInt64, turn: Int, width: Float) -> RowDisplay {
        var pen = Pen()
        let x: Float = 18, cw = width - 36
        pen.boxes.append(BoxPrim(x: x, y: 0, w: cw, h: 300, radius: 12, style: .hairline, color: .codeBorder, scroller: nil, start: nil))
        _ = pen.write("Lab page \(turn)", label, .textSecondary, x: x + 14, middle: 18)
        pen.place(.htmlRender(id: "lab-\(turn)", deviceId: "lab", path: "/lab/\(turn).html", scrolls: false), x + 1, 36, cw - 2, 262)
        pen.place(.htmlExpand(id: "lab-\(turn)", deviceId: "lab", path: "/lab/\(turn).html", title: "Lab page \(turn)"), x + cw - 36, 0, 36, 36)
        return pen.display(key: key, version: 1, width: width, height: 300)
    }
}

final class HeavyPage: FileLoad, @unchecked Sendable {
    private var sent = false

    init() { super.init(noHandle: NoHandle()) }

    required init(unsafeFromHandle handle: UInt64) { fatalError() }

    override func next() async throws -> Data? {
        defer { sent = true }
        return sent ? nil : Data(HeavyTranscript.page.utf8)
    }

    override func original() async throws -> Data { Data(HeavyTranscript.page.utf8) }
    override func progress() -> Double? { nil }
    override func cancel() {}
}

final class HeavyFrame: LayoutFrame, @unchecked Sendable {
    struct Row {
        let place: RowPlacement
        let base: UInt32?
        let display: RowDisplay?
    }

    private let base: LayoutFrame
    private let rows: [Row]
    private let total: Float
    private let places: [UInt64: UInt32]

    init(base: LayoutFrame, rows: [Row], total: Float) {
        self.base = base
        self.rows = rows
        self.total = total
        places = Dictionary(rows.map { ($0.place.key, $0.place.index) }, uniquingKeysWith: { a, _ in a })
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) { fatalError() }

    private func first(below y: Float) -> Int {
        var (low, high) = (0, rows.count)
        while low < high {
            let mid = (low + high) / 2
            if rows[mid].place.y + rows[mid].place.height <= y { low = mid + 1 } else { high = mid }
        }
        return low
    }

    private func row(_ index: UInt32) -> Row? { Int(index) < rows.count ? rows[Int(index)] : nil }

    override func rowsIn(y0: Float, y1: Float) -> [RowPlacement] { rows[first(below: y0)...].prefix { $0.place.y < y1 }.map(\.place) }
    override func indexAt(y: Float) -> UInt32? { rows.isEmpty ? nil : UInt32(min(first(below: y), rows.count - 1)) }
    override func indexOf(key: UInt64) -> UInt32? { places[key] }
    override func placement(index: UInt32) -> RowPlacement? { row(index)?.place }
    override func display(index: UInt32) -> RowDisplay? { row(index).flatMap { $0.display ?? $0.base.flatMap(base.display) } }
    override func rowCount() -> UInt32 { UInt32(rows.count) }
    override func totalHeight() -> Float { total }
    override func width() -> Float { base.width() }
    override func styles() -> [StyleDesc] { base.styles() + HeavyTranscript.styles }
    override func styleCount() -> UInt32 { base.styleCount() + UInt32(HeavyTranscript.styles.count) }
    override func revision() -> UInt64 { base.revision() }
    override func buildMicros() -> UInt64 { base.buildMicros() }
    override func catchingUp() -> Bool { base.catchingUp() }
    override func messageBlocks(index: UInt32) -> [MessageBlock] { row(index)?.base.map(base.messageBlocks) ?? [] }
    override func messageText(index: UInt32) -> String? { row(index)?.base.flatMap(base.messageText) }
    override func branch(index: UInt32) -> BranchOffer? { row(index)?.base.flatMap(base.branch) }
    override func badge(key: UInt64, index: UInt32) -> BadgeCard? { base.badge(key: key, index: index) }
    override func plainText() -> String { base.plainText() }
}
#endif
