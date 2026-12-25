import UIKit

struct DelegatedAsk: Equatable {
    let requestId: String
    let questionId: String
    let isApproval: Bool
    let destructive: Bool
    let code: String?
    let words: String?
    let options: [String]

    enum Answer {
        case allow, deny, option(String), openChat
    }

    init?(_ input: InputRequest?) {
        guard let input, let q = input.questions.first else { return nil }
        requestId = input.requestId
        questionId = q.id
        isApproval = input.isApproval
        destructive = input.destructive
        let text = q.question.isEmpty ? q.header : q.question
        if input.isApproval {
            code = Self.backticked(text)
            words = code == nil ? text : nil
            options = []
        } else {
            code = nil
            words = text
            let few = input.questions.count == 1 && !q.multiSelect && !q.options.isEmpty && q.options.count <= 5
            options = few ? q.options : []
        }
    }

    static func backticked(_ text: String) -> String? {
        guard let open = text.firstIndex(of: "`") else { return nil }
        let rest = text[text.index(after: open)...]
        guard let close = rest.firstIndex(of: "`") else { return nil }
        let code = rest[..<close].trimmingCharacters(in: .whitespacesAndNewlines)
        return code.isEmpty ? nil : code
    }
}
