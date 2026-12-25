package sh.zeron.android.core

import android.content.Context

/** Chats whose live runs show as one line: the person's choice, kept on this phone. */
class HiddenRuns(context: Context) {
    private val prefs = context.getSharedPreferences("hidden-runs", Context.MODE_PRIVATE)

    fun contains(chatId: String): Boolean = prefs.getBoolean(chatId, false)

    fun set(chatId: String, hidden: Boolean) {
        val edit = prefs.edit()
        if (hidden) edit.putBoolean(chatId, true) else edit.remove(chatId)
        edit.apply()
    }
}
