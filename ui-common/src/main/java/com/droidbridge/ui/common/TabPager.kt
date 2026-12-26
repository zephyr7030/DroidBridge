package com.droidbridge.ui.common

import androidx.compose.foundation.MutatorMutex
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.rememberLifecycleOwner
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first

/** The primary tabs: the page in front, and whether the others are built. */
class Tabs(val pager: PagerState) {
    internal var kept by mutableIntStateOf(0)
    private val selection = MutatorMutex()

    suspend fun select(index: Int) = selection.mutate {
        if (kept == 0) {
            keepAll()
            // The next frame builds them, and the slide starts with the one after it.
            repeat(2) { withFrameNanos {} }
        }
        pager.animateScrollToPage(index)
    }

    internal fun keepAll() {
        kept = pager.pageCount - 1
    }
}

/**
 * The primary tabs side by side. Building a page takes several frames, which would drop out of the
 * slide to it, so once the first page has settled the others are built and kept as well. Only the
 * page in front is resumed, and only once the slide has ended; the others keep what they show and read
 * nothing.
 */
@Composable
fun TabPager(tabs: Tabs, key: (Int) -> Any, page: @Composable (Int) -> Unit) {
    val pager = tabs.pager
    LaunchedEffect(tabs) {
        delay(FIRST_PAGE_SETTLE_MILLIS)
        snapshotFlow { pager.isScrollInProgress }.first { !it }
        tabs.keepAll()
    }
    DisposableEffect(tabs) { onDispose { tabs.kept = 0 } }
    HorizontalPager(state = pager, key = key, beyondViewportPageCount = tabs.kept, modifier = Modifier.fillMaxSize()) { index ->
        val inFront by remember(pager, index) { derivedStateOf { pager.settledPage == index } }
        val owner = rememberLifecycleOwner(maxLifecycle = if (inFront) Lifecycle.State.RESUMED else Lifecycle.State.STARTED)
        CompositionLocalProvider(LocalLifecycleOwner provides owner) { page(index) }
    }
}

private const val FIRST_PAGE_SETTLE_MILLIS = 700L
