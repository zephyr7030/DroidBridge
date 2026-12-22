package com.droidbridge.ui.common

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.rememberLifecycleOwner
import kotlinx.coroutines.delay

/**
 * The primary tabs side by side. Building a page takes several frames, which would drop out of the
 * slide to it, so once the first page has settled the others are built and kept as well. Only the
 * page in front is resumed, and only once the slide has ended; the others keep what they show and read
 * nothing.
 */
@Composable
fun TabPager(pager: PagerState, key: (Int) -> Any, page: @Composable (Int) -> Unit) {
    var kept by remember { mutableIntStateOf(0) }
    LaunchedEffect(pager) {
        delay(FIRST_PAGE_SETTLE_MILLIS)
        kept = pager.pageCount - 1
    }
    HorizontalPager(state = pager, key = key, beyondViewportPageCount = kept, modifier = Modifier.fillMaxSize()) { index ->
        val inFront by remember(pager, index) { derivedStateOf { pager.settledPage == index } }
        val owner = rememberLifecycleOwner(maxLifecycle = if (inFront) Lifecycle.State.RESUMED else Lifecycle.State.STARTED)
        CompositionLocalProvider(LocalLifecycleOwner provides owner) { page(index) }
    }
}

private const val FIRST_PAGE_SETTLE_MILLIS = 700L
