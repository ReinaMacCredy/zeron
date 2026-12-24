package sh.zeron.android.transcript

import uniffi.zeron_core.Widget
import uniffi.zeron_core.WidgetKind

internal data class WidgetSlot(val kind: Class<out WidgetKind>, val nth: Int)

/**
 * One row's widgets, each under a name that a line added after it doesn't change. A widget equal to the one shown
 * is handed back as that same instance: Compose skips it by identity, and the core makes every version's anew.
 */
internal class WidgetSlots {
    private var shown = emptyMap<WidgetSlot, Widget>()

    fun next(widgets: List<Widget>): Map<WidgetSlot, Widget> {
        val counts = HashMap<Class<out WidgetKind>, Int>()
        val next = LinkedHashMap<WidgetSlot, Widget>(widgets.size * 2)
        for (w in widgets) {
            val kind = w.kind.javaClass
            val nth = counts[kind] ?: 0
            counts[kind] = nth + 1
            val slot = WidgetSlot(kind, nth)
            next[slot] = shown[slot]?.takeIf { it == w } ?: w
        }
        shown = next
        return next
    }
}
