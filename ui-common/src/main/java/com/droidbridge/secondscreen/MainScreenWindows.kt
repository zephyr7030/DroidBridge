package com.droidbridge.secondscreen

import android.util.Log
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * The windows this App shows over the main screen while agents work. None of them may be in a
 * picture an agent takes of that screen, or under a touch it sends there.
 *
 * [announce] is told before the first one appears and after the last one has gone. It answers
 * whether they have to stay aside for now, or null where [stepAside] is always called.
 */
class MainScreenWindows(
    private val scope: CoroutineScope,
    private val announce: suspend (shown: Boolean) -> Boolean? = { null },
) {
    interface Movable {
        /** Returns whether it was in the way; called on the main thread. */
        fun stepAside(aside: Boolean): Boolean
    }

    private val windows = MutableStateFlow(emptySet<Movable>())
    private val mutableAside = MutableStateFlow(false)
    private val moves = AtomicInteger()
    private val announcing = Mutex()
    private var announced = false

    val aside: StateFlow<Boolean> = mutableAside.asStateFlow()

    /** Before [window] is shown; it is out of the way already when it has to be. */
    suspend fun enter(window: Movable) {
        windows.update { it + window }
        tell()
        if (aside.value) withContext(Dispatchers.Main) { window.stepAside(true) }
    }

    fun leave(window: Movable) {
        windows.update { it - window }
        scope.launch { tell() }
    }

    /** Whoever is told what is shown has only just connected. */
    suspend fun announceAgain() {
        announcing.withLock { announced = false }
        tell()
    }

    /** Returns once Android has applied it, so that nothing of them is seen or touched. */
    suspend fun stepAside(aside: Boolean) {
        moves.incrementAndGet()
        mutableAside.value = aside
        val shown = windows.value.ifEmpty { return }
        val moved = withContext(Dispatchers.Main) { shown.count { it.stepAside(aside) } }
        if (moved > 0 && aside) delay(ASIDE_MS)
    }

    private suspend fun tell() = announcing.withLock {
        val shown = windows.value.isNotEmpty()
        if (shown == announced) return@withLock
        val before = moves.get()
        try {
            val stay = announce(shown)
            announced = shown
            // A move that came meanwhile is newer than the answer.
            if (stay != null && moves.get() == before) mutableAside.value = stay
        } catch (error: Exception) {
            if (error is CancellationException) throw error
            Log.w("DroidBridge", "the windows over the main screen were not announced", error)
        }
    }

    private companion object {
        /** A few frames: Android puts a window's new state in force after the call that set it. */
        const val ASIDE_MS = 60L
    }
}
