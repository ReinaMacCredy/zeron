package sh.zeron.android.ui

import kotlinx.coroutines.async

data class ModelPickerRow(val id: String, val label: String, val detail: String?)

class ModelPickerTab(
    val harness: String,
    val label: String,
    val footer: String? = null,
    val load: suspend () -> List<ModelPickerRow>,
)

suspend fun <T> within(ms: Long, block: suspend () -> T): T? {
    val answer = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default).async { runCatching { block() }.getOrNull() }
    return kotlinx.coroutines.withTimeoutOrNull(ms) { answer.await() }
}
