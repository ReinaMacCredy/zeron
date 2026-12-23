package sh.zeron.android.ui

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import uniffi.zeron_core.CoreClient
import uniffi.zeron_core.ModelMenuGroup
import uniffi.zeron_core.ModelMenuListener
import uniffi.zeron_core.ModelProvider
import java.lang.ref.WeakReference

data class ModelPickerRow(val id: String, val label: String, val detail: String?)

class ModelPickerTab(
    val harness: String,
    val label: String,
    val footer: String? = null,
    val loading: Boolean,
    val error: String?,
    val rows: List<ModelPickerRow>,
    val retry: () -> Unit,
)

const val INSTANCE = "instance:"

val ModelProvider.key: String get() = instanceId?.let { INSTANCE + it } ?: harness

class ModelMenuState(client: CoreClient, deviceId: String, first: List<ModelProvider>, agents: Boolean, accounts: Boolean) {
    private val menu = client.openModelMenu(deviceId, first, agents, accounts, Relay(WeakReference(this)))
    var groups by mutableStateOf(menu.groups())
        private set
    var harnesses by mutableStateOf(menu.harnesses())
        private set

    private fun changed() {
        groups = menu.groups()
        harnesses = menu.harnesses()
    }

    /** The core keeps its listener: one that held this state would keep both for good. */
    private class Relay(private val state: WeakReference<ModelMenuState>) : ModelMenuListener {
        override fun onChange() {
            Handler(Looper.getMainLooper()).post { state.get()?.changed() }
        }
    }

    fun tab(group: ModelMenuGroup, label: String, footer: String? = null) = ModelPickerTab(
        group.provider.key,
        label,
        footer,
        group.loading,
        group.error,
        group.models.map { ModelPickerRow(it.id, it.label, it.description) }.distinctBy { it.id },
        retry = { menu.retry(group.provider) },
    )
}
