package sh.zeron.android.ui.composer

import androidx.annotation.DrawableRes
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.camera.view.PreviewView
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.launch
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.rememberReduceMotion
import java.io.File

internal val DarkControl = Color(0xB31C1C1E)

@Composable
internal fun DarkCircle(
    @DrawableRes icon: Int,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tint: Color = Color.White,
) {
    Surface(onClick = onClick, enabled = enabled, shape = CircleShape, color = DarkControl, contentColor = tint, modifier = modifier.size(44.dp)) {
        Box(contentAlignment = Alignment.Center) { ZIcon(icon, label, Modifier.size(20.dp).alpha(if (enabled) 1f else 0.4f)) }
    }
}

@Composable
internal fun CameraPanel(live: Boolean, onBack: () -> Unit, onPhoto: (File) -> Unit) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current
    val reduce = rememberReduceMotion()
    val scope = rememberCoroutineScope()
    val finder = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
        }
    }
    val capture = remember { ImageCapture.Builder().setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY).build() }
    val seen = remember { Animatable(0f) }
    var front by remember { mutableStateOf(false) }
    var flash by remember { mutableStateOf(false) }
    var hasFlash by remember { mutableStateOf(false) }
    var expanded by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }

    LifecycleResumeEffect(live, front) {
        val preview = Preview.Builder().build().also { it.setSurfaceProvider(finder.surfaceProvider) }
        var provider: ProcessCameraProvider? = null
        val job = if (!live) null else scope.launch {
            val p = ProcessCameraProvider.awaitInstance(context)
            provider = p
            val selector = if (front) CameraSelector.DEFAULT_FRONT_CAMERA else CameraSelector.DEFAULT_BACK_CAMERA
            val camera = runCatching { p.bindToLifecycle(lifecycle, selector, preview, capture) }.getOrNull() ?: return@launch
            hasFlash = camera.cameraInfo.hasFlashUnit()
            seen.animateTo(1f, tween(250))
        }
        onPauseOrDispose {
            job?.cancel()
            provider?.unbind(preview, capture)
        }
    }

    fun snap() {
        if (busy || !live) return
        busy = true
        scope.launch {
            seen.snapTo(0.25f)
            seen.animateTo(1f, tween(200))
        }
        val dir = File(context.cacheDir, "camera").apply { mkdirs() }
        val file = File(dir, "capture-${System.currentTimeMillis()}.jpg")
        capture.takePicture(
            ImageCapture.OutputFileOptions.Builder(file).build(),
            ContextCompat.getMainExecutor(context),
            object : ImageCapture.OnImageSavedCallback {
                override fun onImageSaved(outputFileResults: ImageCapture.OutputFileResults) {
                    busy = false
                    onPhoto(file)
                }

                override fun onError(exception: ImageCaptureException) {
                    busy = false
                    file.delete()
                }
            },
        )
    }

    val fan by animateFloatAsState(
        if (expanded) 1f else 0f,
        spring(dampingRatio = if (reduce) 1f else 0.82f, stiffness = 438f),
        label = "camera-options",
    )
    fun Modifier.fanned(step: Int) = graphicsLayer {
        alpha = fan
        if (!reduce) {
            translationY = (1f - fan) * 60.dp.toPx() * step
            scaleX = 0.5f + 0.5f * fan
            scaleY = 0.5f + 0.5f * fan
        }
    }.then(if (expanded) Modifier else Modifier.clearAndSetSemantics { })
    Box(Modifier.fillMaxSize().background(Color.Black).testTag("camera-panel")) {
        AndroidView({ finder }, Modifier.fillMaxSize().graphicsLayer { alpha = seen.value })
        DarkCircle(ZIcons.ArrowLeft, "Back", onBack, Modifier.align(Alignment.BottomStart).padding(24.dp).testTag("camera-back"))
        Shutter(!busy, reduce, ::snap, Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp))
        Column(
            Modifier.align(Alignment.BottomEnd).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            DarkCircle(
                if (flash) ZIcons.BoltFilled else ZIcons.Bolt,
                "Flash",
                {
                    flash = !flash
                    capture.flashMode = if (flash) ImageCapture.FLASH_MODE_ON else ImageCapture.FLASH_MODE_OFF
                },
                Modifier.fanned(2).semantics { stateDescription = if (flash) "On" else "Off" }.testTag("camera-flash"),
                enabled = expanded && hasFlash,
                tint = if (flash) Color(0xFFFFD60A) else Color.White,
            )
            DarkCircle(
                ZIcons.Refresh,
                "Switch camera",
                {
                    scope.launch { seen.animateTo(0f, tween(120)) }
                    front = !front
                },
                Modifier.fanned(1).testTag("camera-flip"),
                enabled = expanded,
            )
            DarkCircle(
                if (expanded) ZIcons.Close else ZIcons.More,
                if (expanded) "Hide camera options" else "Camera options",
                { expanded = !expanded },
                Modifier.testTag("camera-more"),
            )
        }
    }
}

@Composable
private fun Shutter(enabled: Boolean, reduce: Boolean, onClick: () -> Unit, modifier: Modifier) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val disc by animateFloatAsState(if (pressed && !reduce) 0.88f else 1f, tween(if (pressed) 80 else 200), label = "shutter")
    Box(
        modifier
            .size(64.dp)
            .background(DarkControl, CircleShape)
            .clickable(interaction, null, enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "Take Photo" }
            .testTag("camera-shutter"),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(52.dp)
                .graphicsLayer {
                    scaleX = disc
                    scaleY = disc
                }
                .background(Color(0xFFEDEDED), CircleShape),
        )
    }
}
