import CoreText
import UIKit

final class RowModel: @unchecked Sendable {
    let display: RowDisplay
    let lines: [CTLine?]
    let runsByLayer: [[Int]]
    private let mathFonts: [UInt8: CTFont]
    private let runSpans: [ClosedRange<CGFloat>]
    private let glyphSpans: [ClosedRange<CGFloat>]

    /// What touches one stretch of `band` points of a layer.
    struct Band {
        fileprivate(set) var boxes: [Int] = []
        fileprivate(set) var runs: [Int] = []
        fileprivate(set) var glyphs: [Int] = []
        fileprivate(set) var fades: [(fade: Int, runs: [Int])] = []
        /// Where in the text its first item starts and its last one ends.
        fileprivate(set) var begin = UInt32.max
        fileprivate(set) var end: UInt32 = 0
        /// Equal prints look the same.
        fileprivate(set) var print = 0
    }

    static let band: CGFloat = 256
    let bands: [[Band]]
    private let heights: [CGFloat]

    init(display: RowDisplay, fonts: StyleFonts) {
        self.display = display
        let text = display.text as NSString
        var lines: [CTLine?] = []
        lines.reserveCapacity(display.runs.count)
        let layers = display.scrollers.count + 1
        var runs = Array(repeating: [Int](), count: layers)
        var runSpans: [ClosedRange<CGFloat>] = []
        var looks: [Int] = []
        for (i, run) in display.runs.enumerated() {
            let range = NSRange(location: Int(run.start), length: Int(run.len))
            var look = Hasher()
            look.combine(run.x)
            look.combine(run.baseline)
            look.combine(run.width)
            look.combine(run.style)
            look.combine(run.color)
            look.combine(run.decoration)
            // Room for the tallest marks over a letter and the deepest tails under it.
            var size: CGFloat = 0
            if range.location + range.length <= text.length, let font = fonts.font(run.style) {
                size = CTFontGetSize(font.font)
                look.combine(size)
                let words = text.substring(with: range)
                look.combine(words)
                let s = NSAttributedString(string: words, attributes: [
                    .font: font.font,
                    .ligature: font.ligatures ? 1 : 0,
                    NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
                ])
                lines.append(CTLineCreateWithAttributedString(s))
            } else {
                lines.append(nil)
            }
            looks.append(look.finalize())
            runSpans.append(CGFloat(run.baseline) - 2 * size...CGFloat(run.baseline) + max(size, 4))
            runs[run.scroller.map { Int($0) + 1 } ?? 0].append(i)
        }
        var mathFonts: [UInt8: CTFont] = [:]
        var unknown = Set<UInt8>()
        for g in display.glyphs {
            if mathFonts[g.font] == nil, !unknown.contains(g.font) {
                if let font = Fonts.mathFont(g.font) { mathFonts[g.font] = font } else { unknown.insert(g.font) }
            }
        }
        self.mathFonts = mathFonts

        let heights = [CGFloat(display.height)] + display.scrollers.map { CGFloat($0.h) }
        var bands = heights.map { [Band](repeating: Band(), count: max(1, Int(($0 / Self.band).rounded(.up)))) }
        var prints = bands.map { [Hasher](repeating: Hasher(), count: $0.count) }
        func put(_ scroller: UInt32?, _ span: ClosedRange<CGFloat>, _ start: UInt32, _ end: UInt32, _ look: Int, _ add: (inout Band) -> Void) {
            let layer = scroller.map { Int($0) + 1 } ?? 0, last = bands[layer].count - 1
            let place = { (y: CGFloat) in Int(min(CGFloat(last), max(0, y / Self.band))) }
            for n in place(span.lowerBound)...place(span.upperBound) {
                add(&bands[layer][n])
                bands[layer][n].begin = min(bands[layer][n].begin, start)
                bands[layer][n].end = max(bands[layer][n].end, end)
                prints[layer][n].combine(look)
            }
        }
        for (i, box) in display.boxes.enumerated() {
            var look = Hasher()
            for v in [box.x, box.y, box.w, box.h, box.radius] { look.combine(v) }
            look.combine(box.style)
            look.combine(box.color)
            put(box.scroller, CGFloat(box.y) - 1...CGFloat(box.y + max(0, box.h)) + 1, box.start ?? 0, box.start.map { $0 + 1 } ?? 0, look.finalize()) { $0.boxes.append(i) }
        }
        var glyphSpans: [ClosedRange<CGFloat>] = []
        for (i, g) in display.glyphs.enumerated() {
            var look = Hasher()
            for v in [g.x, g.y, g.size] { look.combine(v) }
            look.combine(g.font)
            look.combine(g.glyph)
            look.combine(g.color)
            var glyph = CGGlyph(g.glyph)
            let box = mathFonts[g.font].map { CTFontGetBoundingRectsForGlyphs($0, .default, &glyph, nil, 1) } ?? .zero
            let scale = CGFloat(g.size) / Fonts.mathReferenceSize
            glyphSpans.append(CGFloat(g.y) - max(0, box.maxY * scale) - 1...CGFloat(g.y) + max(0, -box.minY * scale) + 1)
            put(g.scroller, glyphSpans[i], g.start, g.start + 1, look.finalize()) { $0.glyphs.append(i) }
        }
        var faded = Set<Int>()
        for (fi, f) in display.fades.enumerated() {
            let layer = f.scroller.map { Int($0) + 1 } ?? 0
            let masked = runs[layer].filter { i in
                let r = display.runs[i]
                guard !faded.contains(i), r.baseline > f.y, r.baseline <= f.y + f.h + 0.5 else { return false }
                return f.edge == .bottom || r.x < f.x + f.w
            }
            faded.formUnion(masked)
            guard !masked.isEmpty else { continue }
            var look = Hasher()
            for v in [f.x, f.y, f.w, f.h] { look.combine(v) }
            look.combine(f.edge)
            for i in masked { look.combine(looks[i]) }
            let span = masked.map { runSpans[$0].lowerBound }.min()!...masked.map { runSpans[$0].upperBound }.max()!
            put(f.scroller, span, 0, 0, look.finalize()) { $0.fades.append((fi, masked)) }
        }
        for (i, run) in display.runs.enumerated() where !faded.contains(i) && lines[i] != nil {
            put(run.scroller, runSpans[i], run.start, run.start + run.len, looks[i]) { $0.runs.append(i) }
        }
        for (layer, hashers) in prints.enumerated() {
            for (n, hasher) in hashers.enumerated() { bands[layer][n].print = hasher.finalize() }
        }
        self.lines = lines
        self.runsByLayer = runs
        self.runSpans = runSpans
        self.glyphSpans = glyphSpans
        self.bands = bands
        self.heights = heights
    }

    /// Nil when the pass shows only some of what the band has.
    func print(layer: Int, band: Int, pass: Pass) -> Int? {
        let b = bands[layer][band]
        return switch pass {
        case .all: b.print
        case let .settled(from): b.end <= from ? b.print : nil
        case .fresh: nil
        }
    }

    /// The part of a band a pass paints on, nil when that is nothing.
    func box(layer: Int, band: Int, pass: Pass) -> ClosedRange<CGFloat>? {
        guard band < bands[layer].count else { return nil }
        let b = bands[layer][band]
        let top = CGFloat(band) * Self.band, bottom = min(heights[layer], top + Self.band)
        guard b.begin != .max, bottom > top else { return nil }
        switch pass {
        case .all: return top...bottom
        case let .settled(from): return b.begin < from || b.begin == 0 ? top...bottom : nil
        case let .fresh(from):
            guard b.end > from else { return nil }
            let boxes = b.boxes.compactMap { i -> ClosedRange<CGFloat>? in
                let box = display.boxes[i]
                return (box.start ?? 0) >= from ? CGFloat(box.y) - 1...CGFloat(box.y + max(0, box.h)) + 1 : nil
            }
            let runs = b.runs.filter { display.runs[$0].start + display.runs[$0].len > from }.map { runSpans[$0] }
            let spans = boxes + runs + b.glyphs.filter { display.glyphs[$0].start >= from }.map { glyphSpans[$0] }
            guard let low = spans.map(\.lowerBound).min(), let high = spans.map(\.upperBound).max() else { return nil }
            let from = max(top, low.rounded(.down)), to = min(bottom, high.rounded(.up))
            return to > from ? from...to : nil
        }
    }

    private static let ramp = CGGradient(colorSpace: CGColorSpaceCreateDeviceGray(), colorComponents: [0, 0, 0, 1], locations: [0, 1], count: 2)!
    private static let rampBottom = CGGradient(colorSpace: CGColorSpaceCreateDeviceGray(), colorComponents: [0, 0, 0, 0.92], locations: [0, 1], count: 2)!

    private func drawRun(_ i: Int, _ line: CTLine, in ctx: CGContext, hairline: CGFloat) {
        let run = display.runs[i]
        let color = Palette.color(run.color).cgColor
        ctx.saveGState()
        ctx.setFillColor(color)
        ctx.translateBy(x: CGFloat(run.x), y: CGFloat(run.baseline))
        ctx.scaleBy(x: 1, y: -1)
        ctx.textPosition = .zero
        CTLineDraw(line, ctx)
        ctx.restoreGState()
        if run.decoration != .none {
            let y = run.decoration == .underline ? CGFloat(run.baseline) + 2 : CGFloat(run.baseline) - 5
            ctx.setFillColor(color)
            ctx.fill(CGRect(x: CGFloat(run.x), y: y, width: CGFloat(run.width), height: max(hairline, 1)))
        }
    }

    private func drawGlyph(_ i: Int, in ctx: CGContext) {
        let g = display.glyphs[i]
        guard let font = mathFonts[g.font] else { return }
        var glyph = CGGlyph(g.glyph)
        var origin = CGPoint.zero
        let scale = CGFloat(g.size) / Fonts.mathReferenceSize
        ctx.saveGState()
        ctx.setFillColor(Palette.color(g.color).cgColor)
        ctx.translateBy(x: CGFloat(g.x), y: CGFloat(g.y))
        ctx.scaleBy(x: scale, y: -scale)
        ctx.textMatrix = .identity
        ctx.textPosition = .zero
        CTFontDrawGlyphs(font, &glyph, &origin, 1, ctx)
        ctx.restoreGState()
    }

    func drawRuns(in rect: CGRect, color: UIColor, ctx: CGContext, traits: UITraitCollection) {
        traits.performAsCurrent {
            ctx.textMatrix = .identity
            ctx.clip(to: rect)
            let cg = color.cgColor
            for i in runsByLayer[0] {
                guard let line = lines[i] else { continue }
                let r = display.runs[i]
                let baseline = CGFloat(r.baseline)
                guard baseline > rect.minY, baseline <= rect.maxY + 2, CGFloat(r.x) < rect.maxX else { continue }
                ctx.saveGState()
                ctx.setFillColor(cg)
                ctx.translateBy(x: CGFloat(r.x), y: baseline)
                ctx.scaleBy(x: 1, y: -1)
                ctx.textPosition = .zero
                CTLineDraw(line, ctx)
                ctx.restoreGState()
            }
        }
    }

    private func drawFades(_ fades: [(fade: Int, runs: [Int])], in ctx: CGContext, hairline: CGFloat) {
        for (fi, runs) in fades {
            let f = display.fades[fi]
            let rect = CGRect(x: CGFloat(f.x), y: CGFloat(f.y), width: CGFloat(f.w), height: CGFloat(f.h))
            ctx.saveGState()
            if f.edge == .trailing {
                ctx.clip(to: CGRect(x: -100_000, y: rect.minY - 40, width: 100_000 + rect.maxX, height: rect.height + 80))
            }
            ctx.beginTransparencyLayer(auxiliaryInfo: nil)
            for i in runs {
                if let line = lines[i] { drawRun(i, line, in: ctx, hairline: hairline) }
            }
            ctx.setBlendMode(.destinationOut)
            switch f.edge {
            case .trailing:
                ctx.saveGState()
                ctx.clip(to: CGRect(x: rect.minX, y: rect.minY - 40, width: rect.width, height: rect.height + 80))
                ctx.drawLinearGradient(Self.ramp, start: CGPoint(x: rect.minX, y: 0), end: CGPoint(x: rect.maxX, y: 0), options: [])
                ctx.restoreGState()
            case .bottom:
                ctx.saveGState()
                ctx.clip(to: CGRect(x: rect.minX - 40, y: rect.minY, width: rect.width + 80, height: rect.height + 40))
                ctx.drawLinearGradient(Self.rampBottom, start: CGPoint(x: 0, y: rect.minY), end: CGPoint(x: 0, y: rect.maxY), options: [.drawsAfterEndLocation])
                ctx.restoreGState()
            }
            ctx.endTransparencyLayer()
            ctx.restoreGState()
        }
    }

    enum Pass {
        case all
        case settled(veilFrom: UInt32)
        case fresh(veilFrom: UInt32)
    }

    func draw(layer: Int, band: Int, in ctx: CGContext, traits: UITraitCollection, hairline: CGFloat, pass: Pass = .all) {
        let band = bands[layer][band]
        traits.performAsCurrent {
            for i in band.boxes {
                let b = display.boxes[i]
                switch pass {
                case .all: break
                case let .settled(from): if let start = b.start, start >= from { continue }
                case let .fresh(from): guard let start = b.start, start >= from else { continue }
                }
                let rect = CGRect(x: CGFloat(b.x), y: CGFloat(b.y), width: CGFloat(b.w), height: CGFloat(b.h))
                let color = Palette.color(b.color).cgColor
                switch b.style {
                case .fill:
                    let path = CGPath(roundedRect: rect, cornerWidth: CGFloat(b.radius), cornerHeight: CGFloat(b.radius), transform: nil)
                    ctx.setFillColor(color)
                    ctx.addPath(path)
                    ctx.fillPath()
                case .hairline:
                    let inset = rect.insetBy(dx: hairline / 2, dy: hairline / 2)
                    let r = max(0, CGFloat(b.radius) - hairline / 2)
                    ctx.setStrokeColor(color)
                    ctx.setLineWidth(hairline)
                    ctx.addPath(CGPath(roundedRect: inset, cornerWidth: r, cornerHeight: r, transform: nil))
                    ctx.strokePath()
                }
            }
            ctx.textMatrix = .identity
            for i in band.runs {
                guard let line = lines[i] else { continue }
                let run = display.runs[i]
                var clip: CGRect?
                switch pass {
                case .all:
                    break
                case let .settled(from):
                    if run.start >= from { continue }
                    if run.start + run.len > from {
                        let dx = CTLineGetOffsetForStringIndex(line, CFIndex(from - run.start), nil)
                        clip = CGRect(x: CGFloat(run.x), y: CGFloat(run.baseline) - 10_000, width: dx, height: 20_000)
                    }
                case let .fresh(from):
                    if run.start + run.len <= from { continue }
                    if run.start < from {
                        let dx = CTLineGetOffsetForStringIndex(line, CFIndex(from - run.start), nil)
                        clip = CGRect(x: CGFloat(run.x) + dx, y: CGFloat(run.baseline) - 10_000, width: 10_000, height: 20_000)
                    }
                }
                if let clip {
                    ctx.saveGState()
                    ctx.clip(to: clip)
                }
                defer { if clip != nil { ctx.restoreGState() } }
                drawRun(i, line, in: ctx, hairline: hairline)
            }
            for i in band.glyphs {
                let start = display.glyphs[i].start
                switch pass {
                case .all: break
                case let .settled(from): if start >= from { continue }
                case let .fresh(from): if start < from { continue }
                }
                drawGlyph(i, in: ctx)
            }
            if case .fresh = pass {} else { drawFades(band.fades, in: ctx, hairline: hairline) }
        }
    }
}

final class StyleFonts: @unchecked Sendable {
    struct Entry {
        let font: CTFont
        let ligatures: Bool
    }

    private let lock = NSLock()
    private var fonts: [UInt16: Entry] = [:]
    private(set) var count = 0

    func update(_ styles: [StyleDesc]) {
        lock.lock()
        defer { lock.unlock() }
        for s in styles where fonts[s.id] == nil {
            fonts[s.id] = Entry(font: Fonts.ctFont(s.face, size: s.size), ligatures: s.ligatures)
        }
        count = fonts.count
    }

    func font(_ id: UInt16) -> Entry? {
        lock.lock()
        defer { lock.unlock() }
        return fonts[id]
    }
}
