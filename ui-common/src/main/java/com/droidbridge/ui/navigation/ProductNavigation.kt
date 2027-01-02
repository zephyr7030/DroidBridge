package com.droidbridge.ui.navigation

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.EntryProviderScope
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.runtime.NavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import com.droidbridge.ui.R
import com.droidbridge.ui.common.TabPager
import com.droidbridge.ui.common.Tabs
import com.droidbridge.ui.common.rememberKeptPage
import kotlinx.coroutines.launch

/**
 * The swipeable tabs in their spatial order, Home in the middle one swipe from each; the order also
 * fixes each tab switch's slide direction. Tasks live on Home, running work first.
 */
enum class PrimaryTab(@StringRes val label: Int, @DrawableRes val icon: Int, val tag: String) {
    Settings(R.string.nav_settings, R.drawable.ic_nav_settings, "nav:settings"),
    Home(R.string.nav_home, R.drawable.ic_nav_home, "nav:home"),
    Automations(R.string.nav_automations, R.drawable.ic_nav_automations, "nav:automations"),
}

/** Where the user is: the pages opened one from another, and the tab of the primary one. */
class ProductNavigation(val backStack: NavBackStack<NavKey>, internal val tabs: Tabs) {
    fun open(page: NavKey) {
        backStack.add(page)
    }

    /** Shows [page] in the place of the one on top. */
    fun replace(page: NavKey) {
        backStack[backStack.lastIndex] = page
    }

    fun back() {
        backStack.removeLastOrNull()
    }

    /** Leaves every opened page behind for [page]. */
    fun restart(page: NavKey = Main) {
        backStack.clear()
        backStack.add(page)
    }

    fun home() {
        tabs.pager.requestScrollToPage(PrimaryTab.Home.ordinal)
        if (backStack.size != 1 || backStack.first() != Main) restart()
    }
}

@Composable
fun rememberProductNavigation(vararg start: NavKey): ProductNavigation {
    val backStack = rememberNavBackStack(*start)
    val pager = rememberPagerState(initialPage = PrimaryTab.Home.ordinal) { PrimaryTab.entries.size }
    return remember(backStack, pager) { ProductNavigation(backStack, Tabs(pager)) }
}

/** Shows the page the user is on. [primary] is the page with the tabs, [pages] are all others. */
@Composable
fun ProductPages(
    navigation: ProductNavigation,
    recoveryRequired: Boolean,
    primary: @Composable () -> Unit,
    pages: EntryProviderScope<NavKey>.() -> Unit,
) {
    val backStack = navigation.backStack
    // MaintenanceRecovery is the bootstrap root exactly while a maintenance blocker exists.
    LaunchedEffect(recoveryRequired) {
        if (recoveryRequired && backStack.lastOrNull() != MaintenanceRecovery) navigation.restart(MaintenanceRecovery)
    }
    val main = rememberKeptPage()
    if (Main in backStack) main.Page(primary)
    // NavDisplay keeps the entry it was first given for a page, so the entry looks its page up again
    // whenever it is drawn: an open page must follow the state its caller passes in.
    val provider by rememberUpdatedState(
        entryProvider<NavKey> {
            entry<Main>(metadata = mapOf(FULL_WIDTH_ENTRY to true)) { main.Entry() }
            pages()
        },
    )
    NavDisplay(
        backStack = backStack,
        onBack = navigation::back,
        // Each route entry owns its screen ViewModel, so a reopened editor requeries its owner.
        entryDecorators = listOf(
            rememberSaveableStateHolderNavEntryDecorator(),
            rememberViewModelStoreNavEntryDecorator(),
            ReadableWidthDecorator,
        ),
        transitionSpec = { PushTransition },
        popTransitionSpec = { PopTransition },
        predictivePopTransitionSpec = { PopTransition },
        entryProvider = { key ->
            val entry = provider(key)
            NavEntry(key, entry.contentKey, entry.metadata) { provider(it).Content() }
        },
    )
}

/**
 * The tab bar and the horizontal pager are two views of one selection: a tap slides the pager to the
 * tab in its spatial direction, and a settled swipe selects its tab. Back from another tab returns to
 * Home first.
 */
@Composable
fun PrimaryShell(navigation: ProductNavigation, page: @Composable (PrimaryTab) -> Unit) {
    val pager = navigation.tabs.pager
    val scope = rememberCoroutineScope()
    fun select(tab: PrimaryTab) {
        scope.launch { navigation.tabs.select(tab.ordinal) }
    }
    BackHandler(enabled = navigation.backStack.size == 1 && pager.targetPage != PrimaryTab.Home.ordinal) {
        select(PrimaryTab.Home)
    }
    NavigationSuiteScaffold(
        navigationSuiteItems = {
            PrimaryTab.entries.forEach { tab ->
                item(
                    selected = pager.currentPage == tab.ordinal,
                    onClick = { select(tab) },
                    icon = {
                        Icon(
                            painterResource(tab.icon),
                            contentDescription = stringResource(tab.label),
                            modifier = Modifier.testTag(tab.tag),
                        )
                    },
                    label = { Text(stringResource(tab.label)) },
                )
            }
        },
    ) {
        TabPager(navigation.tabs, key = { PrimaryTab.entries[it].tag }) { index ->
            ReadableWidth { page(PrimaryTab.entries[index]) }
        }
    }
}

private const val PAGE_SLIDE_MILLIS = 300

/** Pages keep a readable line length on wide windows such as a landscape phone; the page ground fills the rest. */
private val READABLE_PAGE_WIDTH = 720.dp

/** The primary shell spans the window so its navigation rail stays at the edge; it bounds each tab page itself. */
private const val FULL_WIDTH_ENTRY = "droidbridge.full_width"

private val ReadableWidthDecorator = NavEntryDecorator<NavKey> { entry ->
    if (entry.metadata[FULL_WIDTH_ENTRY] == true) entry.Content() else ReadableWidth { entry.Content() }
}

@Composable
private fun ReadableWidth(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background), contentAlignment = Alignment.TopCenter) {
        Box(Modifier.widthIn(max = READABLE_PAGE_WIDTH).fillMaxHeight()) { content() }
    }
}

/** A child page slides in from the right over the page that stays beneath it. */
private val PushTransition = ContentTransform(
    targetContentEnter = slideInHorizontally(tween(PAGE_SLIDE_MILLIS)) { width -> width },
    // Fully opaque for the whole slide, so the parent stays visible beneath the incoming page.
    initialContentExit = fadeOut(tween(PAGE_SLIDE_MILLIS), targetAlpha = 1f),
    targetContentZIndex = 1f,
)

/** Going back slides the child page out to the right, uncovering the page beneath. */
private val PopTransition = ContentTransform(
    targetContentEnter = EnterTransition.None,
    initialContentExit = slideOutHorizontally(tween(PAGE_SLIDE_MILLIS)) { width -> width },
    targetContentZIndex = -1f,
)
