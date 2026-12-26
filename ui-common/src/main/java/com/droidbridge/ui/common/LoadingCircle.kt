package com.droidbridge.ui.common

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import com.droidbridge.ui.R

/**
 * The one sign of a page still at work. It turns only on the page in front: pages are kept built beside
 * and beneath it, and one of them waiting for its first read would redraw the whole window with every
 * frame, which also keeps the frames of a scroll queued behind the finger.
 */
@Composable
fun LoadingCircle(modifier: Modifier = Modifier, size: Dp = LoadingCircleSize) {
    val loading = stringResource(R.string.state_loading)
    val page by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    Box(modifier.size(size).semantics { contentDescription = loading }) {
        if (page.isAtLeast(Lifecycle.State.RESUMED)) CircularProgressIndicator(Modifier.size(size))
    }
}

private val LoadingCircleSize = 40.dp
