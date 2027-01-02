package com.droidbridge.ui.common

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex

/**
 * Rereads what a page shows for as long as the user can see it: connections and Tasks change
 * without telling the page. The first read is made as the page appears.
 */
@Composable
fun KeepCurrent(key: Any? = Unit, everyMillis: Long = POLL_MILLIS, refresh: suspend () -> Unit) {
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(owner, key, everyMillis) {
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                refresh()
                delay(everyMillis)
            }
        }
    }
}

private const val POLL_MILLIS = 2_000L

/**
 * One background read among the requests of a page, which run one at a time so that an earlier
 * answer never replaces a later one. With another request under way the next round reads instead.
 */
internal suspend fun Mutex.readIfFree(read: suspend () -> Unit) {
    if (!tryLock()) return
    try {
        read()
    } finally {
        unlock()
    }
}

/** The host's reply, or null when none arrived. */
internal suspend fun <T> answer(request: suspend () -> T): T? = try {
    request()
} catch (error: CancellationException) {
    throw error
} catch (_: Exception) {
    null
}
