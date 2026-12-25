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
            code = q.command
            words = code == nil ? text : nil
            options = []
        } else {
            code = nil
            words = text
            let few = input.questions.count == 1 && !q.multiSelect && !q.options.isEmpty && q.options.count <= 5
            options = few ? q.options : []
        }
    }
}
