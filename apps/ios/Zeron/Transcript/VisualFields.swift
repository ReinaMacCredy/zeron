import UIKit

/// The text field over the box a visual draws for its `ui.input`, or its quiz's written answer.
final class VisualFieldView: UITextField, UITextFieldDelegate, VisualControlPart {
    private let id: UInt64
    private weak var session: VisualSession?
    private let onEditing: (UIView?) -> Void
    private var revision: UInt32?

    init(id: UInt64, session: VisualSession, onEditing: @escaping (UIView?) -> Void) {
        self.id = id
        self.session = session
        self.onEditing = onEditing
        super.init(frame: .zero)
        delegate = self
        textColor = Palette.text
        tintColor = Palette.accent
        returnKeyType = .done
        clearButtonMode = .never
        accessibilityIdentifier = "visual-field"
        addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.session?.typeText(control: self.id, text: self.text ?? "")
        }, for: .editingChanged)
    }

    required init?(coder: NSCoder) { fatalError() }

    func draws(_ kind: ControlKind) -> Bool {
        if case .input = kind { true } else { false }
    }

    func configure(_ c: VisualControl, openURL: @escaping (URL) -> Void) {
        guard case let .input(value, hint, size, changed) = c.kind else { return }
        let wanted = Fonts.ui(.sans, CGFloat(size))
        if font != wanted { font = wanted }
        attributedPlaceholder = NSAttributedString(string: hint, attributes: [.foregroundColor: Palette.tertiary, .font: wanted])
        accessibilityLabel = c.label
        if revision != changed {
            revision = changed
            text = value
        }
        if isEnabled != c.enabled {
            isEnabled = c.enabled
            textColor = c.enabled ? Palette.text : Palette.tertiary
        }
    }

    override func textRect(forBounds bounds: CGRect) -> CGRect { bounds.insetBy(dx: 12, dy: 0) }
    override func editingRect(forBounds bounds: CGRect) -> CGRect { textRect(forBounds: bounds) }
    override func placeholderRect(forBounds bounds: CGRect) -> CGRect { textRect(forBounds: bounds) }

    func textFieldDidBeginEditing(_ textField: UITextField) { onEditing(self) }
    func textFieldDidEndEditing(_ textField: UITextField) { onEditing(nil) }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        session?.submit(control: id)
        if text?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false { resignFirstResponder() }
        return false
    }
}

/// A native menu over what the core drew: a `ui.select`'s options, or a fault's Copy error.
final class VisualMenuView: UIButton, VisualControlPart {
    private let id: UInt64
    private weak var session: VisualSession?
    private var kind: ControlKind?

    init(id: UInt64, session: VisualSession) {
        self.id = id
        self.session = session
        super.init(frame: .zero)
        showsMenuAsPrimaryAction = true
    }

    required init?(coder: NSCoder) { fatalError() }

    func draws(_ kind: ControlKind) -> Bool {
        switch kind {
        case .select, .problem: true
        default: false
        }
    }

    func configure(_ c: VisualControl, openURL: @escaping (URL) -> Void) {
        isEnabled = c.enabled
        accessibilityLabel = c.label
        guard kind != c.kind else { return }
        kind = c.kind
        switch c.kind {
        case let .select(options, selected, shown):
            accessibilityValue = shown
            menu = UIMenu(options: .singleSelection, children: options.enumerated().map { i, option in
                UIAction(title: option, state: selected == UInt32(i) ? .on : .off) { [weak self] _ in
                    guard let self else { return }
                    self.session?.choose(control: self.id, index: UInt32(i))
                }
            })
        case let .problem(message, reason):
            let copy = UIAction(title: "Copy error", image: UIImage(systemName: "doc.on.doc")) { _ in
                UIPasteboard.general.string = message
            }
            menu = UIMenu(title: reason ?? "", children: [copy])
        default:
            break
        }
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: -4, dy: -max(0, (44 - bounds.height) / 2)).contains(point)
    }
}
