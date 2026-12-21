import UIKit

final class FilesViewController: UIViewController {
    private let app: AppModel
    private let place: SidePaneController.Place

    init(app: AppModel, place: SidePaneController.Place) {
        self.app = app
        self.place = place
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }
}
