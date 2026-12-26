package com.droidbridge.secondscreen

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Settings
import android.util.Log
import com.droidbridge.ui.R
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * How the user stops an agent on the main screen: a small window, or a notification while there may
 * be none or the user cannot see it. The Runtime says when it is due, and it goes once that is not
 * renewed. [stop] receives the press.
 *
 * [service] is the accessibility service while it runs: nothing covers or hides its windows.
 */
class MainScreenNotice(
    private val context: Context,
    private val stop: Class<out BroadcastReceiver>,
    private val windows: MainScreenWindows,
    private val service: () -> Context? = { null },
) {
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val changing = Mutex()

    /** Callers that do not wait are still served in the order they called. */
    private val inOrder = Dispatchers.Default.limitedParallelism(1)
    private var notified = false

    private class Shown(val window: SecondScreenWindow, val service: Context?) {
        var life: Job? = null
        var agent: String? = null
        var until = 0L
    }

    private var shown: Shown? = null

    /** Knows where the user left it. */
    private var lastWindow: Shown? = null

    /** A [renewal] does not bring back a notification the user has swiped away. */
    suspend fun show(agent: String?, renewal: Boolean, lifetimeMillis: Long) = changing.withLock {
        if (showWindow(agent, lifetimeMillis)) {
            if (notified) post(agent, renewal = true, lifetimeMillis)
        } else {
            closeWindow()
            post(agent, renewal, lifetimeMillis)
        }
    }

    /** [show] for a caller that must not wait. */
    fun showSoon(agent: String?, renewal: Boolean, lifetimeMillis: Long) {
        scope.launch(inOrder) { show(agent, renewal, lifetimeMillis) }
    }

    /** [remove] for a caller that must not wait. */
    fun removeSoon() {
        scope.launch(inOrder) { remove() }
    }

    suspend fun remove() = changing.withLock {
        closeWindow()
        clearNotification()
    }

    private suspend fun showWindow(agent: String?, lifetimeMillis: Long): Boolean {
        val service = service()
        if (service == null && !Settings.canDrawOverlays(context)) return false
        if (shown?.service !== service) closeWindow()
        val window = lastWindow?.takeIf { it.service === service }?.window
            ?: SecondScreenWindow(context, scope, service, windows)
        val current = shown ?: Shown(window, service).also { lastWindow = it }
        try {
            current.window.showMainScreen(agent) { context.sendBroadcast(stopIntent()) }
        } catch (error: Exception) {
            if (error is CancellationException) throw error
            Log.w("DroidBridge", "the main screen window was refused", error)
            return false
        }
        current.agent = agent
        current.until = System.currentTimeMillis() + lifetimeMillis
        if (shown == null) {
            shown = current
            clearNotification()
        }
        current.life?.cancel()
        current.life = scope.launch {
            val watched = launch { watch(current) }
            delay(lifetimeMillis)
            watched.cancel()
            // On its own, since closing ends this one. A renewal may have come first.
            val own = coroutineContext.job
            scope.launch { changing.withLock { if (shown === current && current.life === own) closeWindow() } }
        }
        return true
    }

    /** Puts the notification beside the window for as long as the user cannot see that. */
    private suspend fun watch(current: Shown) {
        // Android does not report the accessibility service's window as seen, and nothing hides that.
        if (current.service != null) return
        val presented = current.window.presented() ?: return
        combine(presented, windows.aside) { seen, aside -> seen || aside }.collectLatest { fine ->
            if (!fine) delay(UNSEEN_MILLIS)
            changing.withLock {
                if (shown !== current) return@withLock
                if (fine) clearNotification()
                else if (!notified) post(current.agent, renewal = false, current.until - System.currentTimeMillis())
            }
        }
    }

    private suspend fun closeWindow() {
        val current = shown ?: return
        shown = null
        current.life?.cancel()
        current.window.close()
    }

    private fun post(agent: String?, renewal: Boolean, lifetimeMillis: Long) {
        if (renewal && notified && manager.activeNotifications.none { it.id == NOTIFICATION_ID }) return
        notified = true
        val pressed = PendingIntent.getBroadcast(
            context, 0, stopIntent(), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        manager.notify(
            NOTIFICATION_ID,
            agentNotice(
                context,
                title = context.getString(
                    R.string.second_screen_working, agent ?: context.getString(R.string.second_screen_agent),
                ),
                folded = R.string.main_screen_notice_folded,
                expanded = R.string.main_screen_notice,
                pressed = pressed,
            ).setTimeoutAfter(lifetimeMillis).build(),
        )
    }

    private fun clearNotification() {
        notified = false
        manager.cancel(NOTIFICATION_ID)
    }

    private fun stopIntent() = Intent(context, stop).addFlags(Intent.FLAG_RECEIVER_FOREGROUND)

    private companion object {
        const val NOTIFICATION_ID = 1102

        /** Longer than the window needs to come back after a step. */
        const val UNSEEN_MILLIS = 1_500L
    }
}
