import ActivityKit
import SwiftUI
import WidgetKit

struct SessionLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: SessionActivityAttributes.self) { context in
            SessionCard(state: context.state, hides: context.attributes.lockHide, stale: context.isStale)
                .activityBackgroundTint(context.state.isAsking(context.isStale) ? SessionTone.askCard : SessionTone.card)
                .activitySystemActionForegroundColor(SessionTone.text)
                .widgetURL(SessionLink.url(context.state.lead?.id))
        } dynamicIsland: { context in
            let state = context.state
            let stale = context.isStale
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    SessionExpandedLeading(state: state, stale: stale)
                        .frame(maxHeight: .infinity, alignment: .center)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    SessionExpandedTrailing(state: state, stale: stale)
                        .frame(maxHeight: .infinity, alignment: .center)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    SessionExpandedBody(state: state, stale: stale)
                }
            } compactLeading: {
                SessionCompactLeading(state: state, stale: stale)
            } compactTrailing: {
                SessionCompactTrailing(state: state, stale: stale)
            } minimal: {
                SessionMinimal(state: state, stale: stale)
            }
            .keylineTint(state.isAsking(stale) ? SessionTone.ask : state.isOld(stale) ? SessionTone.tertiary : SessionTone.accent)
            .widgetURL(SessionLink.url(state.lead?.id))
        }
    }
}
