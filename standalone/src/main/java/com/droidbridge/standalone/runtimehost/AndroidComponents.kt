package com.droidbridge.standalone.runtimehost

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.app.AlarmManager
import android.app.Notification
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.ServiceConnection
import android.os.Bundle
import android.os.IBinder
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import com.droidbridge.standalone.DroidBridgeApplication
import com.droidbridge.standalone.execution.android.AndroidExecutionException
import com.droidbridge.standalone.execution.android.AndroidPrimitive
import com.droidbridge.standalone.execution.android.BackgroundStartOptions
import com.droidbridge.standalone.execution.android.CapabilityRegistration
import com.droidbridge.standalone.execution.android.NotificationActionFact
import com.droidbridge.standalone.execution.android.NotificationOperationSurface
import com.droidbridge.standalone.execution.android.NotificationPlatform
import com.droidbridge.standalone.execution.android.ObservedNotification
import com.droidbridge.standalone.execution.android.RegisteredCapabilityState
import com.droidbridge.standalone.execution.android.MAX_ACTIVE_NOTIFICATIONS
import com.droidbridge.standalone.execution.android.MAX_NOTIFICATION_ACTIONS
import com.droidbridge.standalone.execution.android.MAX_NOTIFICATION_ACTION_TITLE_BYTES
import com.droidbridge.standalone.execution.android.MAX_NOTIFICATION_KEY_BYTES
import com.droidbridge.standalone.execution.android.MAX_NOTIFICATION_TEXT_BYTES
import com.droidbridge.standalone.execution.android.MAX_NOTIFICATION_TITLE_BYTES
import com.droidbridge.standalone.execution.android.boundedUtf8
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class DroidBridgeNotificationListenerService : NotificationListenerService() {
    private val componentGeneration = AtomicLong(SystemClock.elapsedRealtimeNanos())
    private var bound = false

    /** In order and off the main thread: a Runtime that is still starting keeps its callers waiting. */
    private val announcements = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private val operations by lazy {
        NotificationOperationSurface(ListenerPlatform(), graph().hostController::validatesFence) {
            announcements.launch {
                NativeRuntime.nativeNotificationPosted(it.packageName, it.title.orEmpty(), it.text.orEmpty())
            }
        }
    }
    private val runtimeConnection = object : ServiceConnection {
        override fun onServiceConnected(name: android.content.ComponentName, service: IBinder) {
            publishConnection(true, componentGeneration.incrementAndGet())
        }

        override fun onServiceDisconnected(name: android.content.ComponentName) {
            publishConnection(false, componentGeneration.incrementAndGet())
        }
    }

    override fun onListenerConnected() {
        operations.connected(
            activeNotifications.orEmpty()
                .asSequence()
                .filter { it.key.encodeToByteArray().size <= MAX_NOTIFICATION_KEY_BYTES }
                .sortedWith(compareByDescending<StatusBarNotification> { it.postTime }.thenBy { it.key })
                .take(MAX_ACTIVE_NOTIFICATIONS)
                .map(::observe)
                .toList(),
        )
        if (!bound) {
            bound = bindService(
                Intent(this, DroidBridgeService::class.java),
                runtimeConnection,
                BIND_AUTO_CREATE,
            )
        } else {
            publishConnection(true, componentGeneration.incrementAndGet())
        }
    }

    private fun publishConnection(available: Boolean, generation: Long) {
        graph().androidExecutionRegistry.register(
            CapabilityRegistration(
                key = "android.notification_listener",
                state = if (available) {
                    RegisteredCapabilityState.Available
                } else {
                    RegisteredCapabilityState.Unavailable
                },
                reason = if (available) null else "LISTENER_DISCONNECTED",
                sourceGeneration = generation,
                executor = operations.takeIf { available },
                primitives = if (available) NOTIFICATION_PRIMITIVES else emptySet(),
            ),
        )
    }

    override fun onListenerDisconnected() {
        operations.disconnected()
        val generation = componentGeneration.incrementAndGet()
        if (bound) publishConnection(false, generation)
        if (bound) unbindService(runtimeConnection)
        bound = false
    }

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        operations.posted(observe(sbn))
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) {
        operations.removed(sbn.key)
    }

    override fun onDestroy() {
        operations.disconnected()
        announcements.cancel()
        if (bound) unbindService(runtimeConnection)
        bound = false
        super.onDestroy()
    }

    private fun observe(sbn: StatusBarNotification): ObservedNotification<StatusBarNotification> {
        val notification = sbn.notification
        val extras = notification.extras
        return ObservedNotification(
            key = sbn.key,
            packageName = sbn.packageName,
            postedAtMillis = sbn.postTime,
            title = boundedUtf8(
                extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString(),
                MAX_NOTIFICATION_TITLE_BYTES,
            ),
            text = boundedUtf8(
                extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString(),
                MAX_NOTIFICATION_TEXT_BYTES,
            ),
            actionCount = notification.actions?.size ?: 0,
            actions = notification.actions.orEmpty().asSequence().take(MAX_NOTIFICATION_ACTIONS + 1).map { action ->
                NotificationActionFact(
                    title = boundedUtf8(action.title?.toString(), MAX_NOTIFICATION_ACTION_TITLE_BYTES),
                    requiresRemoteInput = action.remoteInputs?.isNotEmpty() == true,
                )
            }.toList(),
            quiet = notification.flags and QUIET_UPDATE_FLAGS != 0,
            summary = notification.flags and Notification.FLAG_GROUP_SUMMARY != 0,
            handle = sbn,
        )
    }

    private inner class ListenerPlatform : NotificationPlatform<StatusBarNotification> {
        override fun cancel(key: String) {
            try {
                cancelNotification(key)
            } catch (_: SecurityException) {
                throw AndroidExecutionException("CAPABILITY_UNAVAILABLE")
            }
        }

        override fun sendAction(handle: StatusBarNotification, index: Int, reply: String?) {
            val action = handle.notification.actions?.getOrNull(index)
            val intent = action?.actionIntent ?: throw AndroidExecutionException("UNSUPPORTED")
            val filled = reply?.let { filled(action, it) }
            try {
                intent.send(
                    this@DroidBridgeNotificationListenerService,
                    0,
                    filled,
                    null,
                    null,
                    null,
                    BackgroundStartOptions.sender(),
                )
            } catch (_: PendingIntent.CanceledException) {
                throw AndroidExecutionException("EXECUTION_FAILED")
            }
        }

        /** What the system's own notification shade adds to the action for a typed reply. */
        private fun filled(action: Notification.Action, reply: String): Intent {
            val input = action.remoteInputs.orEmpty().firstOrNull { it.allowFreeFormInput }
                ?: throw AndroidExecutionException("UNSUPPORTED", reason = "this action offers fixed choices only")
            // An immutable intent would reach the app without the text.
            if (action.actionIntent.isImmutable) {
                throw AndroidExecutionException("UNSUPPORTED", reason = "the app accepts no reply here")
            }
            return Intent().addFlags(Intent.FLAG_RECEIVER_FOREGROUND).also {
                RemoteInput.addResultsToIntent(
                    action.remoteInputs, it, Bundle().apply { putCharSequence(input.resultKey, reply) },
                )
                RemoteInput.setResultsSource(it, RemoteInput.SOURCE_FREE_FORM_INPUT)
            }
        }
    }

    private fun graph() = (application as DroidBridgeApplication).requireRuntimeGraph()

    private companion object {
        const val QUIET_UPDATE_FLAGS = Notification.FLAG_ONLY_ALERT_ONCE or Notification.FLAG_ONGOING_EVENT
        val NOTIFICATION_PRIMITIVES = setOf(
            AndroidPrimitive.NotificationSnapshot,
            AndroidPrimitive.NotificationDismiss,
            AndroidPrimitive.NotificationAction,
        )
    }
}

/**
 * Boot, package-replacement, time, timezone and exact-alarm grant broadcasts only reload the
 * owner/store and reconcile the APK-hosted alarm from canonical due truth (S-LIFE-004); no tool
 * side effect runs. A grant needs it because revoking the permission cancelled the armed alarm.
 * The same wake brings back an enabled remote connection.
 */
class RuntimeReconcileReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action !in ACTIONS) return
        deliverAutomationWake(context, goAsync(), "automation_reconcile")
    }

    private companion object {
        val ACTIONS = setOf(
            Intent.ACTION_BOOT_COMPLETED,
            Intent.ACTION_MY_PACKAGE_REPLACED,
            Intent.ACTION_TIME_CHANGED,
            Intent.ACTION_TIMEZONE_CHANGED,
            AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED,
        )
    }
}

/**
 * The Shizuku user service's keep-alive wake: it runs as shell, which may send this broadcast but
 * may not start the non-exported Runtime service itself. The App is on the device-idle allowlist
 * by then, which is what admits the foreground-service start from the background.
 */
class KeepAliveWakeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != DroidBridgeService.ACTION_KEEPALIVE_WAKE) return
        val started = runCatching {
            context.startForegroundService(
                Intent(context, DroidBridgeService::class.java).setAction(DroidBridgeService.ACTION_KEEPALIVE_WAKE),
            )
        }
        if (started.isFailure) NativeRuntime.nativeRecordHostFault("FGS_START_REJECTED", "keepalive_wake")
    }
}

/** The admitted wake trigger of the single APK exact alarm (S-LIFE-003). */
class ExactAlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        deliverAutomationWake(context, goAsync(), "automation_exact_alarm")
    }
}

/**
 * Holds the broadcast only through bounded admission and re-arm: the keeper service is started
 * so admitted work keeps its Runtime process, then the scheduler rescans. A failure is recorded
 * instead of being dropped with the broadcast.
 */
private fun deliverAutomationWake(
    context: Context,
    pending: BroadcastReceiver.PendingResult,
    phase: String,
) {
    try {
        val keeper = runCatching {
            context.startForegroundService(
                Intent(context, DroidBridgeService::class.java)
                    .setAction(DroidBridgeService.ACTION_AUTOMATION_WAKE)
                    .putExtra(DroidBridgeService.EXTRA_AUTOMATION_PHASE, phase),
            )
        }
        if (keeper.isFailure) {
            NativeRuntime.nativeRecordHostFault("FGS_START_REJECTED", phase)
        }
    } finally {
        pending.finish()
    }
}
