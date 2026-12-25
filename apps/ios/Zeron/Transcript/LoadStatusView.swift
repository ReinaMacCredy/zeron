import UIKit

/// Stands where a page or a file will be: how it is coming along, or why it isn't and Retry.
final class LoadStatusView: UIView {
    var onRetry: (() -> Void)?
    private let what: String
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let message = UILabel()
    private let retry: UIButton
    private var counting: Task<Void, Never>?

    init(what: String, retryId: String) {
        self.what = what
        var style = UIButton.Configuration.gray()
        style.title = "Retry"
        style.image = UIImage(systemName: "arrow.clockwise", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium))
        style.imagePadding = 6
        style.cornerStyle = .capsule
        style.baseForegroundColor = Palette.text
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Fonts.ui(.sansMedium, 14)
            return a
        }
        retry = UIButton(configuration: style)
        super.init(frame: .zero)
        spinner.color = Palette.tertiary
        message.font = Fonts.ui(.sans, 13)
        message.textColor = Palette.secondary
        message.textAlignment = .center
        message.numberOfLines = 0
        retry.accessibilityIdentifier = retryId
        retry.addAction(UIAction { [weak self] _ in self?.onRetry?() }, for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [spinner, message, retry])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor, constant: 16),
            stack.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 8),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit { counting?.cancel() }

    /// A load of more than a second says how far it is, when that is known.
    func wait(progress: @escaping () -> Double? = { nil }) {
        isHidden = false
        spinner.startAnimating()
        spinner.isHidden = false
        message.text = "Loading \(what)"
        retry.isHidden = true
        counting?.cancel()
        counting = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(1))
            while !Task.isCancelled, let self {
                if let part = progress() { message.text = "Loading \(what) \(Int(part * 100))%" }
                try? await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    func fail(_ error: Error) {
        counting?.cancel()
        spinner.stopAnimating()
        spinner.isHidden = true
        message.text = failure(error)
        retry.isHidden = false
    }

    func done() {
        counting?.cancel()
        spinner.stopAnimating()
        isHidden = true
    }

    private func failure(_ error: Error) -> String {
        switch error as? CoreError {
        case let .HostUnavailable(detail)? where detail.hasSuffix("timed out"):
            "The computer this \(what) is on is taking too long to answer. The connection may be slow."
        case .HostUnavailable?:
            "The computer this \(what) is on isn't reachable. It may be asleep or offline."
        case .Network?:
            "This device is offline."
        case .Unsupported?:
            what == "page" ? "The computer this page is on needs a newer Zeron to show it." : "This \(what) has no preview on the phone."
        case .Auth?:
            "Sign in again to load this \(what)."
        case .NotFound?, .HostError?:
            "The computer this \(what) is on couldn't read it."
        default:
            "Couldn't load this \(what)."
        }
    }
}
