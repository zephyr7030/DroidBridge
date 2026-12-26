package com.droidbridge.ui.common

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.layout.LazyLayoutCacheWindow
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable

/**
 * The state of a page's list. It builds one screen of rows ahead while the phone has time and keeps one
 * behind: a row, and even more a whole group, takes longer to build than a frame of the scroll that
 * brings it in.
 */
@Composable
@OptIn(ExperimentalFoundationApi::class)
fun rememberPageListState(): LazyListState = rememberLazyListState(cacheWindow = PageCacheWindow)

@OptIn(ExperimentalFoundationApi::class)
private val PageCacheWindow = LazyLayoutCacheWindow(aheadFraction = 1f, behindFraction = 1f)
