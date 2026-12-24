import UIKit

/// One layer of a row, painted on sheets of `RowModel.band` points: a tall row holds only the sheets near the screen, and
/// a new version paints again only those that look different.
final class RowPaper: UIView {
    /// `print` is nil for a sheet that shows only some of its words, which no later one can be compared with.
    private var sheets: [Int: (canvas: RowCanvas, print: Int?)] = [:]
    private var spare: [RowCanvas] = []
    private var model: RowModel?
    private var layerIndex = 0
    private var pass: RowModel.Pass = .all
    private var span: ClosedRange<Int>?

    /// The height of the layer when its row was first shown. Words are set from the bottom of a picture, to the pixel, so
    /// every sheet starts with the part of a pixel this height ends in, as one picture of the whole layer would.
    var ends: CGFloat = 0
    /// The part near the screen, in its own points; nothing is painted without one.
    var near: ClosedRange<CGFloat>? {
        didSet { if near != oldValue { lay(changed: false) } }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ model: RowModel, layer: Int, pass: RowModel.Pass) {
        self.model = model
        layerIndex = layer
        self.pass = pass
        lay(changed: true)
    }

    func clear() {
        model = nil
        lay(changed: true)
    }

    private func lay(changed: Bool) {
        var wanted: ClosedRange<Int>?
        if let model, let near {
            let last = model.bands[layerIndex].count - 1
            let place = { (y: CGFloat) in Int(min(CGFloat(last), max(0, y / RowModel.band))) }
            wanted = place(near.lowerBound)...place(near.upperBound)
        }
        guard changed || wanted != span else { return }
        span = wanted
        // One more on either side stays, so a list that rocks by a point does not paint a sheet over and over.
        for i in sheets.keys where wanted.map({ i < $0.lowerBound - 1 || i > $0.upperBound + 1 }) ?? true { drop(i) }
        guard let model, let wanted else { return }
        let within = Set(sheets.keys).union(wanted)
        UIView.performWithoutAnimation {
            for i in within {
                guard let box = model.box(layer: layerIndex, band: i, pass: pass) else {
                    drop(i)
                    continue
                }
                lay(i, in: box, of: model)
            }
        }
    }

    private func lay(_ i: Int, in box: ClosedRange<CGFloat>, of model: RowModel) {
        let print = model.print(layer: layerIndex, band: i, pass: pass)
        let scale = max(1, traitCollection.displayScale)
        let whole = { (y: CGFloat) in (y * scale).rounded() / scale }
        let frame = CGRect(x: 0, y: box.lowerBound, width: bounds.width, height: whole(box.upperBound) - box.lowerBound)
        let phase = ends - whole(ends)
        let canvas: RowCanvas
        if let live = sheets[i] {
            canvas = live.canvas
            if print != nil, print == live.print, canvas.frame == frame, canvas.phase == phase {
                canvas.model = model
                canvas.pass = pass
                return
            }
        } else {
            canvas = spare.popLast() ?? {
                let made = RowCanvas()
                addSubview(made)
                return made
            }()
            canvas.isHidden = false
        }
        sheets[i] = (canvas, print)
        canvas.frame = frame
        canvas.phase = phase
        canvas.model = model
        canvas.place = (layerIndex, i)
        canvas.pass = pass
        canvas.setNeedsDisplay()
    }

    private func drop(_ i: Int) {
        guard let canvas = sheets.removeValue(forKey: i)?.canvas else { return }
        canvas.isHidden = true
        canvas.model = nil
        canvas.layer.contents = nil
        spare.append(canvas)
    }
}
