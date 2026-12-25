package sh.zeron.android.ui

import android.widget.Toast
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CancellationException
import sh.zeron.android.design.ZIcons
import sh.zeron.android.transcript.LoadStatus
import uniffi.zeron_core.CoreException
import uniffi.zeron_core.FileLoad
import java.io.Serializable

/** A chat's file, or with a [device] one named by its whole path there. Saved, so its viewer stays open when the phone turns. */
data class OpenFile(val name: String, val path: String, val device: String? = null) : Serializable

private sealed interface Content {
    class Picture(val image: ImageBitmap) : Content
    class Text(val text: String) : Content
}

/** Opens at once and shows a file as it comes. Closed, it takes the download along. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OpenFileViewer(file: OpenFile, load: FileLoad, openUrl: (String) -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var attempt by remember(load) { mutableIntStateOf(0) }
    var content by remember(load) { mutableStateOf<Content?>(null) }
    var failure by remember(load) { mutableStateOf<String?>(null) }
    LaunchedEffect(load, attempt) {
        failure = null
        try {
            while (true) {
                val bytes = load.next() ?: break
                content = decodePicture(bytes)?.let { Content.Picture(it) } ?: Content.Text(bytes.toString(Charsets.UTF_8))
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            when {
                content is Content.Picture -> Toast.makeText(context, "Couldn't load the current picture. This copy may be old or blurred.", Toast.LENGTH_LONG).show()
                content != null -> Toast.makeText(context, "Couldn't load the current file. This copy may be old.", Toast.LENGTH_LONG).show()
                e is CoreException.Unsupported -> failure = "This file has no preview on the phone."
                else -> failure = "Couldn't load this file."
            }
        }
    }
    DisposableEffect(load) { onDispose { load.cancel() } }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        when (val shown = content) {
            is Content.Picture -> Picture(shown.image, onDismiss, file.path, load::original)
            is Content.Text -> TextFile(file.name, file.path, shown.text, openUrl, onDismiss)
            null -> {
                DialogSystemBars()
                Scaffold(
                    topBar = {
                        TopAppBar(
                            title = { Text(file.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            navigationIcon = { TonalCircleButton(ZIcons.Close, "Close", onClick = onDismiss, modifier = Modifier.padding(start = 8.dp), size = 44.dp) },
                        )
                    },
                ) { padding ->
                    Box(Modifier.fillMaxSize().padding(padding)) {
                        LoadStatus("file", failure, onRetry = { attempt++ }, progress = load::progress)
                    }
                }
            }
        }
    }
}
