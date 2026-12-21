import Foundation

/// "Agent may extend to" for a model with long context. With long context off
/// the core lists no limits, so the levels are those of its smallest long size
/// and picking one turns long context on.
struct ContextExtend: Equatable {
    var levels: [String]
    var level: Int

    init?(model: ModelInfo, config: ChatConfig) {
        guard let card = contextCard(model: model, config: config, tokens: nil) else { return nil }
        if card.longContext {
            levels = card.limits
            level = Int(card.limit)
        } else {
            levels = contextCard(model: model, config: pickContext(model: model, config: config, position: 1), tokens: nil)?.limits ?? []
            level = 0
        }
    }

    static func pick(_ level: Int, model: ModelInfo, config: ChatConfig) -> ChatConfig {
        guard let card = contextCard(model: model, config: config, tokens: nil) else { return config }
        if card.longContext { return pickContextLimit(model: model, config: config, limit: UInt32(level)) }
        guard level > 0 else { return config }
        return pickContextLimit(model: model, config: pickContext(model: model, config: config, position: 1), limit: UInt32(level))
    }
}
