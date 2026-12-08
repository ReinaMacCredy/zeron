import Photos
import UIKit

final class RecentPhotosGrid: UIView, UICollectionViewDataSource, UICollectionViewDelegate, UICollectionViewDataSourcePrefetching {
    var onBack: (() -> Void)?
    var onAllPhotos: (() -> Void)?
    var onAdd: (([String], [String: UIImage]) -> Void)?

    private static let gap: CGFloat = 2

    private let limit: Int
    private let assets: PHFetchResult<PHAsset>
    private let imageManager = PHCachingImageManager()
    private let attached: [String]
    private var selected: [String]
    private var previews: [String: UIImage] = [:]
    private var thumbSize = CGSize(width: 200, height: 200)
    private let collection: UICollectionView
    private let backButton = UIButton(type: .system)
    private let mainButton = UIButton(type: .system)

    static func recent() -> PHFetchResult<PHAsset> {
        let options = PHFetchOptions()
        options.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: false)]
        options.fetchLimit = 240
        options.predicate = NSPredicate(format: "mediaType == %d OR mediaType == %d", PHAssetMediaType.image.rawValue, PHAssetMediaType.video.rawValue)
        return PHAsset.fetchAssets(with: options)
    }

    init(limit: Int, attached: [String], assets: PHFetchResult<PHAsset>) {
        self.limit = limit
        self.assets = assets
        self.attached = attached
        selected = attached

        let layout = UICollectionViewCompositionalLayout { _, environment in
            let side = (environment.container.effectiveContentSize.width - 2 * Self.gap) / 3
            let item = NSCollectionLayoutItem(layoutSize: .init(widthDimension: .absolute(max(1, side)), heightDimension: .fractionalHeight(1)))
            let group = NSCollectionLayoutGroup.horizontal(layoutSize: .init(widthDimension: .fractionalWidth(1), heightDimension: .absolute(max(1, side))), subitems: [item])
            group.interItemSpacing = .flexible(Self.gap)
            let section = NSCollectionLayoutSection(group: group)
            section.interGroupSpacing = Self.gap
            return section
        }
        collection = UICollectionView(frame: .zero, collectionViewLayout: layout)
        super.init(frame: .zero)
        build()
    }

    required init?(coder: NSCoder) { fatalError() }

    private func build() {
        collection.backgroundColor = .clear
        collection.dataSource = self
        collection.delegate = self
        collection.prefetchDataSource = self
        collection.allowsMultipleSelection = true
        collection.contentInset.bottom = 80
        collection.verticalScrollIndicatorInsets.bottom = 80
        collection.contentInsetAdjustmentBehavior = .never
        collection.register(PhotoCell.self, forCellWithReuseIdentifier: "photo")
        collection.accessibilityIdentifier = "attach-grid"
        collection.translatesAutoresizingMaskIntoConstraints = false
        addSubview(collection)

        var back = UIButton.Configuration.glass()
        back.image = UIImage(systemName: "chevron.left", withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .semibold))
        back.baseForegroundColor = .white
        back.cornerStyle = .capsule
        backButton.configuration = back
        backButton.overrideUserInterfaceStyle = .dark
        mainButton.overrideUserInterfaceStyle = .dark
        backButton.accessibilityLabel = "Back"
        backButton.accessibilityIdentifier = "attach-grid-back"
        backButton.addAction(UIAction { [weak self] _ in self?.onBack?() }, for: .touchUpInside)
        backButton.translatesAutoresizingMaskIntoConstraints = false
        addSubview(backButton)

        mainButton.accessibilityIdentifier = "attach-grid-main"
        mainButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            if self.selected == self.attached { self.onAllPhotos?() } else { self.onAdd?(self.selected, self.previews) }
        }, for: .touchUpInside)
        mainButton.translatesAutoresizingMaskIntoConstraints = false
        addSubview(mainButton)
        refreshMainButton()

        NSLayoutConstraint.activate([
            collection.topAnchor.constraint(equalTo: topAnchor),
            collection.leadingAnchor.constraint(equalTo: leadingAnchor),
            collection.trailingAnchor.constraint(equalTo: trailingAnchor),
            collection.bottomAnchor.constraint(equalTo: bottomAnchor),
            backButton.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            backButton.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -24),
            backButton.widthAnchor.constraint(equalToConstant: 44),
            backButton.heightAnchor.constraint(equalToConstant: 44),
            mainButton.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            mainButton.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -24),
            mainButton.heightAnchor.constraint(equalToConstant: 44),
        ])
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let side = (bounds.width - 2 * Self.gap) / 3 * (window?.screen.scale ?? 3)
        if side > 0 { thumbSize = CGSize(width: side, height: side) }
    }

    private func refreshMainButton() {
        let changed = selected != attached
        let added = selected.filter { !attached.contains($0) }.count
        var config: UIButton.Configuration = changed ? .prominentGlass() : .glass()
        config.title = !changed ? "All Photos" : added == 0 ? "Done" : "Add \(added)"
        config.baseForegroundColor = .white
        if changed { config.baseBackgroundColor = Palette.accent }
        config.cornerStyle = .capsule
        config.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 20, bottom: 0, trailing: 20)
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = UIFont.systemFont(ofSize: 17, weight: .semibold)
            return a
        }
        UIView.animate(withDuration: 0.25, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.mainButton.configuration = config
            self.layoutIfNeeded()
        }
    }

    // MARK: Data

    private func asset(at indexPath: IndexPath) -> PHAsset? {
        indexPath.item < assets.count ? assets[indexPath.item] : nil
    }

    func collectionView(_ collectionView: UICollectionView, numberOfItemsInSection section: Int) -> Int {
        assets.count
    }

    func collectionView(_ collectionView: UICollectionView, cellForItemAt indexPath: IndexPath) -> UICollectionViewCell {
        let cell = collectionView.dequeueReusableCell(withReuseIdentifier: "photo", for: indexPath) as! PhotoCell
        guard let asset = asset(at: indexPath) else { return cell }
        cell.assetId = asset.localIdentifier
        cell.show(duration: asset.mediaType == .video ? asset.duration : nil)
        cell.badge(selected.firstIndex(of: asset.localIdentifier).map { $0 + 1 }, animated: false)
        let options = PHImageRequestOptions()
        options.isNetworkAccessAllowed = true
        options.deliveryMode = .opportunistic
        imageManager.requestImage(for: asset, targetSize: thumbSize, contentMode: .aspectFill, options: options) { [weak cell] image, _ in
            guard let cell, cell.assetId == asset.localIdentifier else { return }
            cell.imageView.image = image
        }
        return cell
    }

    func collectionView(_ collectionView: UICollectionView, prefetchItemsAt indexPaths: [IndexPath]) {
        imageManager.startCachingImages(for: indexPaths.compactMap(asset(at:)), targetSize: thumbSize, contentMode: .aspectFill, options: nil)
    }

    func collectionView(_ collectionView: UICollectionView, cancelPrefetchingForItemsAt indexPaths: [IndexPath]) {
        imageManager.stopCachingImages(for: indexPaths.compactMap(asset(at:)), targetSize: thumbSize, contentMode: .aspectFill, options: nil)
    }

    // Selection lives in `selected` (ordered), not the collection view's.
    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt indexPath: IndexPath) -> Bool {
        guard let asset = asset(at: indexPath) else { return false }
        if let i = selected.firstIndex(of: asset.localIdentifier) {
            selected.remove(at: i)
        } else if selected.count < limit {
            selected.append(asset.localIdentifier)
            previews[asset.localIdentifier] = (collectionView.cellForItem(at: indexPath) as? PhotoCell)?.imageView.image
        } else {
            UINotificationFeedbackGenerator().notificationOccurred(.warning)
            return false
        }
        UISelectionFeedbackGenerator().selectionChanged()
        for case let cell as PhotoCell in collectionView.visibleCells {
            guard let id = cell.assetId else { continue }
            cell.badge(selected.firstIndex(of: id).map { $0 + 1 }, animated: true)
        }
        refreshMainButton()
        return false
    }
}

private final class PhotoCell: UICollectionViewCell {
    let imageView = UIImageView()
    private let badgeLabel = UILabel()
    private let durationLabel = UILabel()
    var assetId: String?

    override init(frame: CGRect) {
        super.init(frame: frame)
        imageView.contentMode = .scaleAspectFill
        imageView.clipsToBounds = true
        imageView.backgroundColor = Palette.controlFill
        imageView.frame = contentView.bounds
        imageView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        contentView.addSubview(imageView)
        badgeLabel.font = UIFont.systemFont(ofSize: 13, weight: .bold)
        badgeLabel.textColor = .white
        badgeLabel.textAlignment = .center
        badgeLabel.layer.cornerRadius = 12
        badgeLabel.layer.borderWidth = 1.5
        badgeLabel.layer.borderColor = UIColor.white.cgColor
        badgeLabel.clipsToBounds = true
        badgeLabel.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(badgeLabel)
        durationLabel.font = UIFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold)
        durationLabel.textColor = .white
        durationLabel.layer.shadowColor = UIColor.black.cgColor
        durationLabel.layer.shadowOpacity = 0.6
        durationLabel.layer.shadowRadius = 2
        durationLabel.layer.shadowOffset = .zero
        durationLabel.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(durationLabel)
        NSLayoutConstraint.activate([
            durationLabel.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -6),
            durationLabel.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -5),
            badgeLabel.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 6),
            badgeLabel.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -6),
            badgeLabel.widthAnchor.constraint(equalToConstant: 24),
            badgeLabel.heightAnchor.constraint(equalToConstant: 24),
        ])
        isAccessibilityElement = true
        accessibilityLabel = "Photo"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(duration: TimeInterval?) {
        let seconds = duration.map { Int($0.rounded()) }
        durationLabel.text = seconds.map { String(format: "%d:%02d", $0 / 60, $0 % 60) }
        accessibilityLabel = duration == nil ? "Photo" : "Video"
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        imageView.image = nil
        assetId = nil
    }

    func badge(_ number: Int?, animated: Bool) {
        let apply = {
            self.badgeLabel.text = number.map(String.init)
            self.badgeLabel.backgroundColor = Palette.accent
            self.badgeLabel.alpha = number == nil ? 0 : 1
            self.contentView.transform = number == nil ? .identity : CGAffineTransform(scaleX: 0.92, y: 0.92)
        }
        accessibilityTraits = number == nil ? .button : [.button, .selected]
        accessibilityValue = number.map { "Selected, \($0)" }
        guard animated, !UIAccessibility.isReduceMotionEnabled else { return apply() }
        UIView.animate(withDuration: 0.3, delay: 0, usingSpringWithDamping: 0.75, initialSpringVelocity: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: apply)
    }
}
