package sh.zeron.android.ui.composer

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.animateRectAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.launch
import sh.zeron.android.ZeronApplication
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.ComposerModel
import sh.zeron.android.ui.Staging
import sh.zeron.android.ui.StagingMedia
import sh.zeron.android.ui.chipContainer
import sh.zeron.android.ui.composerContainer
import sh.zeron.android.ui.rememberReduceMotion
import kotlin.math.PI
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private enum class Page { Menu, Library, Camera }

private object GridPicks {
    val ids = HashMap<Uri, String>()
    var askedForAccess = false

    fun attached(model: ComposerModel): List<Uri> {
        val order = model.images.mapIndexed { i, image -> image.id to i }.toMap()
        return ids.entries.filter { it.value in order }.sortedBy { order[it.value] }.map { it.key }
    }
}

class Attachments internal constructor(
    internal val stage: (List<Uri>, Boolean) -> Unit,
    internal val pickPhotos: () -> Unit,
    internal val pickFiles: () -> Unit,
)

@Composable
fun rememberAttachments(model: ComposerModel): Attachments {
    val context = LocalContext.current
    val scope = LocalLifecycleOwner.current.lifecycleScope
    val stage: (List<Uri>, Boolean) -> Unit = remember(model, context, scope) {
        { uris, fromGrid ->
            val tiles = uris.take((Staging.MAX_IMAGES - model.images.size - model.staging.size).coerceAtLeast(0)).map { it to StagingMedia(Staging.isVideo(context, it)) }
            model.staging.addAll(tiles.map { it.second })
            scope.launch {
                for ((uri, tile) in tiles) {
                    if (tile !in model.staging) continue
                    val job = launch {
                        tile.poster = Staging.poster(context, uri, tile.video)
                        val item = Staging.stageMedia(context, uri, tile.poster) { toast(context, Staging.VIDEO_TOO_BIG) }
                        if (!model.staging.remove(tile) || item == null) return@launch
                        model.images.add(item)
                        if (fromGrid) GridPicks.ids[uri] = item.id
                    }
                    tile.job = job
                    job.join()
                    model.staging.remove(tile)
                }
            }
        }
    }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(Staging.MAX_IMAGES)) { stage(it, false) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { stage(it, false) }
    return remember(stage, photos, files) {
        Attachments(
            stage,
            { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) },
            { files.launch(arrayOf("image/*", "video/*")) },
        )
    }
}

private fun toast(context: Context, message: String, action: String? = null, run: (() -> Unit)? = null) =
    (context.applicationContext as ZeronApplication).model.toast(message, action, run)

private fun <T> settle(seconds: Float): FiniteAnimationSpec<T> =
    spring(dampingRatio = 1f, stiffness = (2 * PI / seconds).let { it * it }.toFloat())

private object TopLeft : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize) = IntOffset.Zero
}

private fun Modifier.frame(rect: () -> Rect) = layout { measurable, constraints ->
    val r = rect()
    val placeable = measurable.measure(Constraints.fixed(r.width.roundToInt().coerceAtLeast(0), r.height.roundToInt().coerceAtLeast(0)))
    layout(constraints.maxWidth, constraints.maxHeight) { placeable.place(r.left.roundToInt(), r.top.roundToInt()) }
}

private fun Modifier.natural(size: Size) = layout { measurable, constraints ->
    val placeable = measurable.measure(Constraints.fixed(size.width.roundToInt().coerceAtLeast(0), size.height.roundToInt().coerceAtLeast(0)))
    layout(constraints.maxWidth, constraints.maxHeight) { placeable.place(0, 0) }
}

private val Inert = Modifier.clearAndSetSemantics { }.pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
    }
}

@Composable
fun AttachCard(model: ComposerModel, attachments: Attachments, anchor: Rect, composerLeft: Float, onClosed: () -> Unit) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val reduce = rememberReduceMotion()
    val scope = rememberCoroutineScope()
    val ime = WindowInsets.ime.getBottom(density)
    val navigation = WindowInsets.navigationBars.getBottom(density)
    val status = WindowInsets.statusBars.getTop(density)
    val window = LocalWindowInfo.current.containerSize

    val hasCamera = remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    val clipboard = remember { context.getSystemService(ClipboardManager::class.java) }
    val canPaste = remember { clipboard?.primaryClipDescription?.hasMimeType("image/*") == true }

    var page by remember { mutableStateOf(Page.Menu) }
    var closing by remember { mutableStateOf(false) }
    val grow = remember { Animatable(if (reduce) 1f else 0f) }
    val fade = remember { Animatable(0f) }
    val shown = remember { Page.entries.associateWith { Animatable(0f) } }
    val blur = remember { Animatable(0f) }

    var access by remember { mutableStateOf(photoAccess(context)) }
    var recent by remember { mutableStateOf<List<RecentMedia>?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        access = photoAccess(context)
        reload++
    }
    fun requestAccess() {
        val blocked = GridPicks.askedForAccess && access == PhotoAccess.Denied &&
            activity != null && photoPermissions().none { ActivityCompat.shouldShowRequestPermissionRationale(activity, it) }
        GridPicks.askedForAccess = true
        if (blocked) {
            context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))
        } else {
            permission.launch(photoPermissions())
        }
    }
    LifecycleResumeEffect(Unit) {
        val now = photoAccess(context)
        if (now != access) access = now
        reload++
        onPauseOrDispose { }
    }
    LaunchedEffect(access, reload) { recent = if (access == PhotoAccess.Denied) emptyList() else recentMedia(context) }

    val attached = remember { GridPicks.attached(model) }
    var selected by remember { mutableStateOf(attached) }
    val limit = Staging.MAX_IMAGES - model.images.size - model.staging.size + attached.size
    val changed = selected != attached
    val adding = selected.count { it !in attached }

    fun toggle(uri: Uri) {
        selected = when {
            uri in selected -> selected - uri
            selected.size < limit -> selected + uri
            else -> {
                haptics.performHapticFeedback(HapticFeedbackType.Reject)
                return
            }
        }
        haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
    }

    fun show(next: Page) {
        if (closing || next == page) return
        val from = page
        page = next
        scope.launch { shown.getValue(from).animateTo(0f, tween(if (reduce) 150 else 100)) }
        scope.launch { shown.getValue(next).animateTo(1f, tween(if (reduce) 150 else 120)) }
        if (!reduce && Build.VERSION.SDK_INT >= 31) {
            scope.launch {
                blur.snapTo(0f)
                blur.animateTo(1f, tween(60, easing = LinearEasing))
                blur.animateTo(0f, tween(60, easing = LinearEasing))
            }
        }
    }

    fun close(then: () -> Unit = {}) {
        if (closing) return
        closing = true
        val content = shown.getValue(page)
        scope.launch {
            if (reduce) {
                launch { content.animateTo(0f, tween(120)) }
                fade.animateTo(0f, tween(120))
            } else {
                launch { content.animateTo(0f, tween(100, delayMillis = 100)) }
                launch { fade.animateTo(0f, tween(120, delayMillis = 120)) }
                grow.animateTo(0f, settle(0.24f))
            }
            then()
            onClosed()
        }
    }

    fun commit() {
        val dropped = attached.filter { it !in selected }.mapNotNull { GridPicks.ids[it] }.toSet()
        val added = selected.filter { it !in attached }
        haptics.performHapticFeedback(HapticFeedbackType.Confirm)
        close {
            if (dropped.isNotEmpty()) model.images.removeAll { it.id in dropped }
            attachments.stage(added, true)
        }
    }

    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            show(Page.Camera)
        } else {
            toast(context, "Camera access is off. Allow it in Settings to take a photo here.", "Settings") {
                context.startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            }
        }
    }
    fun openCamera() {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            show(Page.Camera)
        } else {
            camera.launch(Manifest.permission.CAMERA)
        }
    }

    fun paste() {
        val uri = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.uri
            ?.takeIf { context.contentResolver.getType(it)?.startsWith("image/") == true }
        close { attachments.stage(listOfNotNull(uri), false) }
    }

    BackHandler(!closing) { if (page != Page.Menu) show(Page.Menu) else close() }

    LaunchedEffect(Unit) {
        launch { shown.getValue(Page.Menu).animateTo(1f, tween(if (reduce) 120 else 100, delayMillis = if (reduce) 0 else 20)) }
        launch { fade.animateTo(1f, tween(if (reduce) 120 else 100)) }
        if (!reduce) grow.animateTo(1f, settle(0.21f))
    }

    val rows = 2 + (if (hasCamera) 1 else 0) + (if (canPaste) 1 else 0)
    val width = window.width.toFloat()
    val height = window.height.toFloat()
    val (menuRect, panelRect) = with(density) {
        val keyboard = ime > 0
        val left = composerLeft + 2.dp.toPx()
        val ceiling = status + 8.dp.toPx()
        val bottom = if (keyboard) height - 12.dp.toPx() else height - max(12.dp.toPx(), navigation.toFloat())
        val menuWidth = min(280.dp.toPx(), width - left - 8.dp.toPx())
        val menuHeight = rows * 64.dp.toPx() + 24.dp.toPx()
        val menuTop = max(ceiling, if (keyboard) height - ime - 178.dp.toPx() else bottom - menuHeight)
        val panelWidth = min(width - 2 * left, 420.dp.toPx())
        val panelHeight = floor(panelWidth * 4 / 3)
        val panelTop = max(ceiling, if (keyboard) menuTop else bottom - panelHeight)
        Rect(left, menuTop, left + menuWidth, menuTop + menuHeight) to
            Rect(left, panelTop, left + panelWidth, panelTop + min(panelHeight, bottom - panelTop))
    }
    val rect by animateRectAsState(if (page == Page.Menu) menuRect else panelRect, if (reduce) snap() else settle(0.22f), label = "attach-card")
    val radius by animateFloatAsState(if (page == Page.Menu) 37f else 40f, if (reduce) snap() else settle(0.22f), label = "attach-radius")
    val tuck = Rect(anchor.center, with(density) { 17.dp.toPx() })
    val peak = with(density) { 8.dp.toPx() }
    val container = composerContainer()

    Popup(
        popupPositionProvider = TopLeft,
        properties = PopupProperties(
            focusable = false,
            dismissOnBackPress = false,
            dismissOnClickOutside = false,
            excludeFromSystemGesture = false,
            clippingEnabled = false,
        ),
    ) {
        Box(Modifier.fillMaxSize().pointerInput(Unit) { detectTapGestures { close() } }) {
            Box(
                Modifier
                    .frame { rect }
                    .graphicsLayer {
                        val r = rect
                        val p = grow.value
                        scaleX = lerp(tuck.width / max(1f, r.width), 1f, p)
                        scaleY = lerp(tuck.height / max(1f, r.height), 1f, p)
                        translationX = lerp(tuck.center.x - r.center.x, 0f, p)
                        translationY = lerp(tuck.center.y - r.center.y, 0f, p)
                        alpha = fade.value
                        shadowElevation = 16.dp.toPx()
                        shape = RoundedCornerShape(radius.dp)
                        clip = true
                    }
                    .background(container)
                    .pointerInput(Unit) { detectTapGestures { } }
                    .testTag("attach-card"),
            ) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .graphicsLayer { renderEffect = if (blur.value > 0f) BlurEffect(blur.value * peak, blur.value * peak) else null },
                ) {
                    for (p in Page.entries.sortedBy { it == page }) {
                        val composed = when (p) {
                            Page.Menu -> true
                            Page.Library -> page == p || shown.getValue(p).value > 0f || recent != null
                            Page.Camera -> page == p || shown.getValue(p).value > 0f
                        }
                        if (!composed) continue
                        key(p) {
                            val natural = if (p == Page.Menu) menuRect.size else panelRect.size
                            Box(
                                Modifier
                                    .natural(natural)
                                    .graphicsLayer {
                                        transformOrigin = TransformOrigin(0f, 0f)
                                        val s = if (reduce) 1f else rect.width / max(1f, natural.width)
                                        scaleX = s
                                        scaleY = s
                                        alpha = shown.getValue(p).value
                                    }
                                    .then(if (p == page) Modifier else Inert),
                            ) {
                                when (p) {
                                    Page.Menu -> Column(Modifier.fillMaxSize().padding(12.dp)) {
                                        if (hasCamera) MenuRow("Camera", ZIcons.Camera, "attach-camera", ::openCamera)
                                        MenuRow("Photos", ZIcons.Gallery, "attach-photos") {
                                            if (access == PhotoAccess.Denied && !GridPicks.askedForAccess) requestAccess()
                                            show(Page.Library)
                                        }
                                        MenuRow("Files", ZIcons.Attach, "attach-files") { close(attachments.pickFiles) }
                                        if (canPaste) MenuRow("Paste image", ZIcons.Paste, "attach-paste", ::paste)
                                    }
                                    Page.Library -> LibraryPanel(
                                        access = access,
                                        media = recent,
                                        selected = selected,
                                        main = when {
                                            !changed -> "All Photos"
                                            adding == 0 -> "Done"
                                            else -> "Add $adding"
                                        },
                                        onToggle = ::toggle,
                                        onAllow = ::requestAccess,
                                        onBack = { show(Page.Menu) },
                                        onMain = { if (changed) commit() else close(attachments.pickPhotos) },
                                    )
                                    Page.Camera -> CameraPanel(
                                        live = page == Page.Camera && !closing,
                                        onBack = { show(Page.Menu) },
                                        onPhoto = { file -> close { attachments.stage(listOf(Uri.fromFile(file)), false) } },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MenuRow(label: String, @DrawableRes icon: Int, tag: String, onClick: () -> Unit) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val highlight by animateFloatAsState(if (pressed) 1f else 0f, tween(if (pressed) 80 else 250), label = "attach-row")
    val fill = chipContainer()
    Row(
        Modifier
            .fillMaxWidth()
            .height(64.dp)
            .drawBehind { drawRoundRect(fill, alpha = highlight, cornerRadius = CornerRadius(22.dp.toPx())) }
            .clickable(interaction, null, role = Role.Button, onClick = onClick)
            .padding(start = 8.dp, end = 12.dp)
            .testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(44.dp).background(fill, CircleShape), contentAlignment = Alignment.Center) {
            ZIcon(icon, null, Modifier.size(22.dp), tint = MaterialTheme.colorScheme.onSurface)
        }
        Spacer(Modifier.width(16.dp))
        Text(label, fontSize = 18.sp, color = MaterialTheme.colorScheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun LibraryPanel(
    access: PhotoAccess,
    media: List<RecentMedia>?,
    selected: List<Uri>,
    main: String,
    onToggle: (Uri) -> Unit,
    onAllow: () -> Unit,
    onBack: () -> Unit,
    onMain: () -> Unit,
) {
    Box(Modifier.fillMaxSize()) {
        when {
            access == PhotoAccess.Denied -> NoAccess(onAllow, Modifier.align(Alignment.Center))
            media != null && media.isEmpty() -> Text(
                "No photos yet",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.align(Alignment.Center),
            )
            media != null -> RecentPhotosGrid(
                media,
                selected,
                onToggle,
                Modifier.fillMaxSize().testTag("attach-grid"),
                contentPadding = PaddingValues(bottom = 92.dp),
                header = if (access == PhotoAccess.Partial) ({ PartialAccess(onAllow) }) else null,
            )
        }
        DarkCircle(ZIcons.ArrowLeft, "Back", onBack, Modifier.align(Alignment.BottomStart).padding(24.dp).testTag("attach-grid-back"))
        AnimatedContent(main, Modifier.align(Alignment.BottomEnd).padding(24.dp), label = "attach-main") { title ->
            Surface(
                onClick = onMain,
                shape = CircleShape,
                color = DarkControl,
                contentColor = Color.White,
                modifier = Modifier.height(44.dp).testTag("attach-grid-main"),
            ) {
                Box(Modifier.padding(horizontal = 20.dp), contentAlignment = Alignment.Center) {
                    Text(title, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
private fun PartialAccess(onAllow: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            "Showing the photos you allowed",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = onAllow) { Text("Select more") }
    }
}

@Composable
private fun NoAccess(onAllow: () -> Unit, modifier: Modifier) {
    Column(modifier.padding(horizontal = 32.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Text(
            "Allow access to show your recent photos here.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(12.dp))
        FilledTonalButton(onClick = onAllow) { Text("Allow access") }
    }
}
