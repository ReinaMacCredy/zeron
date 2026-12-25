import UIKit

/// A run full screen: its pictures one step at a time. While it runs the newest step shows, until the
/// person goes back to an older one.
final class ControlRunViewController: UIViewController, UICollectionViewDataSource, UICollectionViewDelegateFlowLayout {
    private let run: () -> ControlRun?
    private let picture: (UInt32) async -> UIImage?
    private let onStop: () -> Void
    private var shown: ControlRun?
    /// The newest picture, so a step that begins shows it at once until its own is here.
    private var last: (still: ControlStill, image: UIImage)?
    private var page = 0
    private let pages: UICollectionView
    private let name = UILabel()
    private let label = UILabel()
    private let count = UILabel()
    private let ticks = StepTicks()
    private var stop: UIButton!

    init(run: @escaping () -> ControlRun?, picture: @escaping (UInt32) async -> UIImage?, onStop: @escaping () -> Void, source: UIView) {
        self.run = run
        self.picture = picture
        self.onStop = onStop
        let layout = UICollectionViewFlowLayout()
        layout.scrollDirection = .horizontal
        layout.minimumLineSpacing = 0
        pages = UICollectionView(frame: .zero, collectionViewLayout: layout)
        super.init(nibName: nil, bundle: nil)
        overrideUserInterfaceStyle = .dark
        preferredTransition = .zoom { [weak source] _ in source }
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        pages.backgroundColor = .clear
        pages.isPagingEnabled = true
        pages.showsHorizontalScrollIndicator = false
        pages.contentInsetAdjustmentBehavior = .never
        pages.dataSource = self
        pages.delegate = self
        pages.register(StepCell.self, forCellWithReuseIdentifier: "step")
        pages.accessibilityIdentifier = "control-run-pages"
        name.font = Fonts.ui(.sansSemibold, TypeScale.size(15))
        name.textColor = Palette.text
        label.font = Fonts.ui(.sansMedium, TypeScale.size(15))
        label.textColor = Palette.text
        label.numberOfLines = 2
        label.accessibilityIdentifier = "control-run-step"
        count.font = Fonts.ui(.sans, TypeScale.size(13))
        count.textColor = Palette.secondary
        count.setContentCompressionResistancePriority(.required, for: .horizontal)
        count.setContentHuggingPriority(.required, for: .horizontal)
        ticks.onPick = { [weak self] i in self?.go(to: i, animated: false) }
        let close = Glass.circleButton(symbol: "xmark", size: 44, pointSize: 15, action: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        close.accessibilityLabel = "Close"
        close.accessibilityIdentifier = "control-run-close"
        stop = Glass.circleButton(symbol: "stop.fill", size: 44, pointSize: 14, action: UIAction { [weak self] _ in self?.onStop() })
        stop.accessibilityLabel = "Stop"
        stop.accessibilityIdentifier = "control-run-stop"
        let words = UIStackView(arrangedSubviews: [label, count])
        words.spacing = 12
        words.alignment = .firstBaseline
        let foot = UIStackView(arrangedSubviews: [words, ticks])
        foot.axis = .vertical
        foot.spacing = 4
        for v in [pages, name, foot] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        view.addSubview(close)
        view.addSubview(stop)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            close.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 16),
            close.topAnchor.constraint(equalTo: safe.topAnchor, constant: 8),
            stop.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -16),
            stop.topAnchor.constraint(equalTo: safe.topAnchor, constant: 8),
            name.centerXAnchor.constraint(equalTo: safe.centerXAnchor),
            name.centerYAnchor.constraint(equalTo: close.centerYAnchor),
            name.leadingAnchor.constraint(greaterThanOrEqualTo: close.trailingAnchor, constant: 12),
            pages.topAnchor.constraint(equalTo: close.bottomAnchor, constant: 12),
            pages.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            pages.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            pages.bottomAnchor.constraint(equalTo: foot.topAnchor, constant: -12),
            foot.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 20),
            foot.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            foot.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -8),
            ticks.heightAnchor.constraint(equalToConstant: 44),
        ])
        refresh()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard pages.bounds.width > 0, pages.contentOffset.x != CGFloat(page) * pages.bounds.width, !pages.isTracking, !pages.isDecelerating else { return }
        pages.collectionViewLayout.invalidateLayout()
        pages.layoutIfNeeded()
        pages.contentOffset.x = CGFloat(page) * pages.bounds.width
    }

    /// Called as the chat repaints: the run may have gone on.
    func refresh() {
        guard isViewLoaded, let next = run(), next != shown else { return }
        let before = shown
        let newest = before.map { page >= $0.steps.count - 1 } ?? true
        shown = next
        name.text = next.title
        stop.isHidden = !next.live
        if before?.steps.count != next.steps.count {
            pages.reloadData()
        } else if before?.steps != next.steps {
            // Not a reload: that may hand the page another cell, without its picture.
            pages.reconfigureItems(at: next.steps.indices.map { IndexPath(item: $0, section: 0) })
        }
        if newest { page = max(0, next.steps.count - 1) }
        page = min(page, max(0, next.steps.count - 1))
        view.setNeedsLayout()
        words()
    }

    private func go(to i: Int, animated: Bool) {
        guard let shown, shown.steps.indices.contains(i), i != page else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        page = i
        pages.setContentOffset(CGPoint(x: CGFloat(i) * pages.bounds.width, y: 0), animated: animated)
        words()
    }

    private func words() {
        guard let shown else { return }
        let newest = page >= shown.steps.count - 1
        label.text = newest && (shown.live || shown.steps.isEmpty) ? shown.status : shown.steps[page].label
        count.text = shown.steps.isEmpty ? nil : "\(page + 1) of \(shown.steps.count)"
        ticks.set(count: shown.steps.count, at: page)
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard scrollView === pages, pages.isTracking || pages.isDecelerating, pages.bounds.width > 0 else { return }
        let now = Int((pages.contentOffset.x / pages.bounds.width).rounded())
        guard now != page, shown?.steps.indices.contains(now) == true else { return }
        page = now
        words()
    }

    func collectionView(_ view: UICollectionView, numberOfItemsInSection section: Int) -> Int { shown?.steps.count ?? 0 }

    func collectionView(_ view: UICollectionView, layout: UICollectionViewLayout, sizeForItemAt index: IndexPath) -> CGSize { view.bounds.size }

    func collectionView(_ view: UICollectionView, cellForItemAt index: IndexPath) -> UICollectionViewCell {
        let cell = view.dequeueReusableCell(withReuseIdentifier: "step", for: index)
        if let cell = cell as? StepCell, let step = shown?.steps[index.item] {
            cell.show(step, ready: last?.still == step.picture ? last?.image : nil) { [weak self] still in
                guard let self, let image = await self.picture(still.seq) else { return nil }
                if still.seq >= self.last?.still.seq ?? 0 { self.last = (still, image) }
                return image
            }
        }
        return cell
    }
}

private final class StepCell: UICollectionViewCell, UIScrollViewDelegate {
    private let zoom = UIScrollView()
    private let picture = UIImageView()
    private let none = UILabel()
    private var seq: UInt32?
    private var asked: ControlStill?

    override init(frame: CGRect) {
        super.init(frame: frame)
        zoom.delegate = self
        zoom.maximumZoomScale = 4
        zoom.showsVerticalScrollIndicator = false
        zoom.showsHorizontalScrollIndicator = false
        zoom.contentInsetAdjustmentBehavior = .never
        picture.contentMode = .scaleAspectFit
        none.text = "No picture of this step"
        none.font = Fonts.ui(.sans, TypeScale.size(14))
        none.textColor = Palette.tertiary
        none.textAlignment = .center
        zoom.addSubview(picture)
        contentView.addSubview(none)
        contentView.addSubview(zoom)
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ step: ControlRunStep, ready: UIImage?, load: @escaping (ControlStill) async -> UIImage?) {
        let wanted = step.picture
        if seq == step.seq {
            // A scroll that goes on has no picture of its own until it ends again: its last one stays.
            if let asked, wanted.map({ $0.seq < asked.seq }) ?? true { return }
            guard asked != wanted || picture.image == nil else { return }
        } else {
            seq = step.seq
            picture.image = nil
            zoom.zoomScale = 1
        }
        asked = wanted
        none.isHidden = wanted != nil
        guard let wanted else { return }
        if let ready {
            picture.image = ready
            return
        }
        Task { @MainActor [weak self] in
            let image = await load(wanted)
            guard let self, self.seq == step.seq, self.asked == wanted else { return }
            if let image { self.picture.image = image }
            self.none.isHidden = self.picture.image != nil
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        none.frame = contentView.bounds
        zoom.frame = contentView.bounds
        guard zoom.zoomScale == 1 else { return }
        picture.frame = zoom.bounds.insetBy(dx: 12, dy: 0)
        zoom.contentSize = zoom.bounds.size
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { picture }
}

/// One mark per step; a finger on them goes through the steps.
private final class StepTicks: UIControl {
    var onPick: ((Int) -> Void)?
    private var total = 0
    private var at = 0

    init() {
        super.init(frame: .zero)
        backgroundColor = .clear
        contentMode = .redraw
        isAccessibilityElement = true
        accessibilityLabel = "Step"
        accessibilityTraits = .adjustable
        accessibilityIdentifier = "control-run-ticks"
    }

    required init?(coder: NSCoder) { fatalError() }

    func set(count: Int, at: Int) {
        total = count
        self.at = at
        accessibilityValue = "\(at + 1) of \(count)"
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard total > 0 else { return }
        let gap: CGFloat = total > 40 ? 1 : 3
        let width = min(48, (bounds.width - gap * CGFloat(total - 1)) / CGFloat(total))
        for i in 0..<total {
            let height: CGFloat = i == at ? 8 : 4
            (i == at ? Palette.accent : Palette.text.withAlphaComponent(0.24)).setFill()
            UIBezierPath(roundedRect: CGRect(x: CGFloat(i) * (width + gap), y: (bounds.height - height) / 2, width: max(1, width), height: height), cornerRadius: 2).fill()
        }
    }

    private func pick(_ touch: UITouch) {
        guard total > 0 else { return }
        let gap: CGFloat = total > 40 ? 1 : 3
        let width = min(48, (bounds.width - gap * CGFloat(total - 1)) / CGFloat(total))
        onPick?(max(0, min(total - 1, Int(touch.location(in: self).x / (width + gap)))))
    }

    override func beginTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        pick(touch)
        return true
    }

    override func continueTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        pick(touch)
        return true
    }

    override func accessibilityIncrement() { onPick?(min(total - 1, at + 1)) }
    override func accessibilityDecrement() { onPick?(max(0, at - 1)) }
}
