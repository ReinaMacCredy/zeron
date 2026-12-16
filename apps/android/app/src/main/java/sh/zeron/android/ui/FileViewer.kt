package sh.zeron.android.ui

import android.content.Intent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import sh.zeron.android.design.GeistMono
import sh.zeron.android.design.ZIcons
import sh.zeron.android.transcript.Transcript
import sh.zeron.android.transcript.TranscriptActions
import sh.zeron.android.transcript.TranscriptState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FileViewer(title: String, path: String, text: String, openUrl: (String) -> Unit, onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        DialogSystemBars()
        val state = remember { TranscriptState().apply { startsAtTop = true } }
        DisposableEffect(state) { onDispose { state.close() } }
        var source by remember { mutableStateOf(false) }
        LaunchedEffect(source) {
            state.offset = 0f
            state.engine.setDocument(path, text, source)
        }
        var menu by remember { mutableStateOf(false) }
        var selecting by remember { mutableStateOf(false) }
        val clipboard = LocalClipboardManager.current
        val context = LocalContext.current
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = { TonalCircleButton(ZIcons.Close, "Close", onClick = onDismiss, modifier = Modifier.padding(start = 8.dp), size = 44.dp) },
                    actions = {
                        Box {
                            TonalCircleButton(ZIcons.More, "More", onClick = { menu = true }, modifier = Modifier.padding(end = 8.dp).testTag("file-viewer-more"), size = 44.dp)
                            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                if (uniffi.zeron_core.fileIsMarkdown(path)) {
                                    DropdownMenuItem(text = { Text(if (source) "Show preview" else "Show source") }, onClick = {
                                        menu = false
                                        source = !source
                                    })
                                }
                                DropdownMenuItem(text = { Text("Select text") }, onClick = {
                                    menu = false
                                    selecting = true
                                })
                                DropdownMenuItem(text = { Text("Copy") }, onClick = {
                                    menu = false
                                    clipboard.setText(AnnotatedString(text))
                                })
                                DropdownMenuItem(text = { Text("Share") }, onClick = {
                                    menu = false
                                    val send = Intent(Intent.ACTION_SEND).apply {
                                        type = "text/plain"
                                        putExtra(Intent.EXTRA_TEXT, text)
                                        putExtra(Intent.EXTRA_SUBJECT, title)
                                    }
                                    context.startActivity(Intent.createChooser(send, null))
                                })
                            }
                        }
                    },
                )
            },
        ) { padding ->
            Transcript(
                state,
                TranscriptActions(openUrl = openUrl, loadImage = { null }, showText = { _, _, _ -> }),
                Modifier.fillMaxSize().padding(padding).testTag("file-viewer"),
            )
        }
        if (selecting) {
            ModalBottomSheet(onDismissRequest = { selecting = false }) {
                SelectionContainer {
                    Text(
                        text,
                        fontFamily = GeistMono,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(24.dp),
                    )
                }
            }
        }
    }
}
