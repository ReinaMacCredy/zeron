import UIKit

final class WorkingListController: SessionListController {
    private let onPick: (String) -> Void

    init(app: AppModel, onPick: @escaping (String) -> Void) {
        self.onPick = onPick
        super.init(app: app)
        title = "Working"
        swipes = false
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        collectionView.accessibilityIdentifier = "working-list"
        navigationItem.largeTitleDisplayMode = .never
        let close = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        close.accessibilityIdentifier = "working-close"
        navigationItem.leftBarButtonItem = close
    }

    override func buildSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        [("working", nil, [], app.working)]
    }

    override func openSession(_ id: String) {
        onPick(id)
    }
}
