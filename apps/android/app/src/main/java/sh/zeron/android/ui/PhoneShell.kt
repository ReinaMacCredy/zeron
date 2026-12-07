package sh.zeron.android.ui

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterExitState
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.animateDp
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import sh.zeron.android.core.AppModel
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.composer.askColor
import sh.zeron.android.ui.composer.rememberWaiting

enum class PhoneTab(val label: String, @DrawableRes val icon: Int) {
    Home("Home", ZIcons.Home),
    Bot("Bot", ZIcons.Bot),
    Tasks("Tasks", ZIcons.TabTasks),
    More("More", ZIcons.Grid),
}

val ShellEase = CubicBezierEasing(0.2f, 0.8f, 0.2f, 1f)

@Composable
fun rememberReduceMotion(): Boolean {
    val resolver = LocalContext.current.contentResolver
    return remember(resolver) {
        android.provider.Settings.Global.getFloat(resolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}

fun <T> shellSpec(ms: Int, reduce: Boolean, easing: Easing = ShellEase): FiniteAnimationSpec<T> =
    if (reduce) tween(REDUCED_MS) else tween(ms, easing = easing)

private const val REDUCED_MS = 120

@Composable
fun rememberDrawerCount(model: AppModel, excluding: String? = null): Int = rememberWaiting(model, excluding).size

@Composable
fun DrawerButton(count: Int, onClick: () -> Unit) {
    BadgedBox(badge = { if (count > 0) Badge(containerColor = askColor(), contentColor = Color.White) { Text("$count") } }) {
        TonalCircleButton(
            ZIcons.Menu,
            if (count > 0) "Sessions, $count need you" else "Sessions",
            onClick = onClick,
            size = 44.dp,
            container = MaterialTheme.colorScheme.surfaceContainerHighest,
        )
    }
}

@Composable
fun ShellTopBar(leading: @Composable () -> Unit, title: (@Composable () -> Unit)? = null, trailing: (@Composable () -> Unit)? = null) {
    Box(Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp).heightIn(min = 48.dp)) {
        Box(Modifier.align(Alignment.CenterStart)) { leading() }
        title?.let { Box(Modifier.align(Alignment.Center).padding(horizontal = 60.dp)) { it() } }
        trailing?.let { Box(Modifier.align(Alignment.CenterEnd)) { it() } }
    }
}

@Composable
fun PhoneShell(
    tabs: List<PhoneTab>,
    tab: PhoneTab,
    onTab: (PhoneTab) -> Unit,
    showBar: Boolean,
    badge: (PhoneTab) -> Int,
    page: @Composable (PhoneTab) -> Unit,
) {
    val reduce = rememberReduceMotion()
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Box(Modifier.weight(1f).fillMaxWidth().then(if (showBar) Modifier.consumeWindowInsets(WindowInsets.navigationBars) else Modifier)) {
            AnimatedContent(
                tab,
                transitionSpec = {
                    (fadeIn(shellSpec(260, reduce)) + if (reduce) EnterTransition.None else scaleIn(shellSpec(300, reduce), initialScale = 0.985f)) togetherWith
                        fadeOut(shellSpec(260, reduce))
                },
                label = "tab",
            ) { t ->
                val blur = transition.animateDp(transitionSpec = { shellSpec(260, reduce) }, label = "tab-blur") {
                    if (it == EnterExitState.Visible || reduce) 0.dp else 10.dp
                }
                Box(Modifier.fillMaxSize().blurLayer { blur.value }) { page(t) }
            }
        }
        AnimatedVisibility(
            showBar,
            enter = fadeIn(shellSpec(300, reduce)) + expandVertically(shellSpec(300, reduce)),
            exit = fadeOut(shellSpec(200, reduce)) + shrinkVertically(shellSpec(300, reduce)),
        ) {
            FloatingNavBar(
                tabs.map { t -> NavItem(t.label, t.icon, t == tab, badge(t)) { onTab(t) } },
                Modifier.navigationBarsPadding().padding(top = 6.dp, bottom = 10.dp),
            )
        }
    }
}

@Composable
fun SessionsDrawer(
    model: AppModel,
    open: Boolean,
    searching: Boolean,
    onSearching: (Boolean) -> Unit,
    tabs: List<PhoneTab>,
    current: PhoneTab?,
    onTab: (PhoneTab) -> Unit,
    onOpen: (String) -> Unit,
    onNew: () -> Unit,
    onSettings: () -> Unit,
    onArchived: () -> Unit,
    onOpenRoute: (String) -> Unit,
    onClose: () -> Unit,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val reduce = rememberReduceMotion()
    val shift = with(LocalDensity.current) { 44.dp.roundToPx() }
    AnimatedVisibility(
        open,
        enter = fadeIn(shellSpec(280, reduce)) + if (reduce) EnterTransition.None else slideInHorizontally(shellSpec(360, reduce)) { -shift },
        exit = fadeOut(shellSpec(280, reduce)) + if (reduce) ExitTransition.None else slideOutHorizontally(shellSpec(360, reduce)) { -shift },
    ) {
        BackHandler { if (searching) onSearching(false) else onClose() }
        val blur = transition.animateDp(transitionSpec = { shellSpec(360, reduce) }, label = "drawer-blur") {
            if (it == EnterExitState.Visible || reduce) 0.dp else 12.dp
        }
        val page = MaterialTheme.colorScheme.background
        val wash = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.09f).compositeOver(page)
        Box(
            Modifier
                .fillMaxSize()
                .blurLayer { blur.value }
                .background(Brush.horizontalGradient(0f to wash, 0.62f to page))
                .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } },
        ) {
            if (searching) {
                SearchScreen(model, onBack = { onSearching(false) }, onOpen = onOpen)
            } else {
                SessionsScreen(
                    model,
                    onOpen = onOpen,
                    onArchived = onArchived,
                    onSettings = onSettings,
                    searchActions = actions,
                    onOpenRoute = onOpenRoute,
                    header = { drawerNav(tabs, current, onTab) },
                )
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .fillMaxWidth()
                        .height(DRAWER_FADE)
                        .background(Brush.verticalGradient(0f to page.copy(alpha = 0f), 0.62f to page)),
                )
                DrawerFoot(onNew = onNew, onSearch = { onSearching(true) }, onSettings = onSettings, modifier = Modifier.align(Alignment.BottomCenter))
            }
        }
    }
}

private val DRAWER_FADE: Dp = 170.dp

private fun Modifier.blurLayer(radius: () -> Dp): Modifier = graphicsLayer {
    val r = radius().toPx()
    renderEffect = if (r > 0f) BlurEffect(r, r) else null
}

private fun LazyListScope.drawerNav(tabs: List<PhoneTab>, current: PhoneTab?, onTab: (PhoneTab) -> Unit) {
    item("drawer-nav") {
        Column(Modifier.padding(start = 14.dp, end = 14.dp, bottom = 6.dp)) {
            for (t in tabs) {
                val on = t == current
                Row(
                    Modifier
                        .padding(bottom = 7.dp)
                        .height(50.dp)
                        .clip(RoundedCornerShape(18.dp))
                        .background(if (on) MaterialTheme.colorScheme.surfaceContainerHighest else Color.Transparent)
                        .clickable(role = Role.Tab) { onTab(t) }
                        .semantics { selected = on }
                        .padding(start = 14.dp, end = 18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    ZIcon(t.icon, null, Modifier.size(24.dp))
                    Text(t.label, style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Medium))
                }
            }
        }
    }
}

@Composable
private fun DrawerFoot(onNew: () -> Unit, onSearch: () -> Unit, onSettings: () -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier.fillMaxWidth().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Surface(
            onClick = onNew,
            shape = RoundedCornerShape(50),
            color = MaterialTheme.colorScheme.inverseSurface,
            contentColor = MaterialTheme.colorScheme.inverseOnSurface,
        ) {
            Row(Modifier.heightIn(min = 56.dp).padding(start = 20.dp, end = 24.dp), verticalAlignment = Alignment.CenterVertically) {
                ZIcon(ZIcons.NewSession, null, Modifier.size(22.dp))
                Spacer(Modifier.width(10.dp))
                Text("New", style = MaterialTheme.typography.titleMedium)
            }
        }
        Spacer(Modifier.weight(1f))
        Surface(shape = RoundedCornerShape(50), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = onSearch) { ZIcon(ZIcons.Search, "Search sessions", Modifier.size(22.dp)) }
                IconButton(onClick = onSettings) { ZIcon(ZIcons.Settings, "Settings", Modifier.size(22.dp)) }
            }
        }
    }
}
