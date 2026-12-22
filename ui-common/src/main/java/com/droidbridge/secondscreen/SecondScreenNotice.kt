package com.droidbridge.secondscreen

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.annotation.StringRes
import com.droidbridge.ui.R

/**
 * The notification beside the small window. Some apps, Settings among them, hide every floating
 * window while they are open, and the user must still be able to stop the agent then.
 */
class SecondScreenNotice(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val action = "${context.packageName}.SECOND_SCREEN_STOP"
    private var title: String? = null
    private var stop: () -> Unit = {}
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = stop()
    }

    init {
        // One left behind by a process that died has a button nobody answers.
        manager.cancel(NOTIFICATION_ID)
    }

    val shown: Boolean get() = title != null

    /** Whether the user lets it appear. */
    val visible: Boolean
        get() = shown && manager.areNotificationsEnabled() &&
            manager.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE

    /** Posted again only when [next] differs, so one the user swiped away stays away. */
    fun show(next: String, stop: () -> Unit) {
        this.stop = stop
        if (next == title) return
        if (!shown) {
            context.registerReceiver(receiver, IntentFilter(action), Context.RECEIVER_NOT_EXPORTED)
        }
        title = next
        val pressed = PendingIntent.getBroadcast(
            context, 0,
            Intent(action).setPackage(context.packageName).addFlags(Intent.FLAG_RECEIVER_FOREGROUND),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        manager.notify(
            NOTIFICATION_ID,
            agentNotice(context, next, R.string.second_screen_notice_folded, R.string.second_screen_notice, pressed).build(),
        )
    }

    fun remove() {
        if (!shown) return
        title = null
        context.unregisterReceiver(receiver)
        manager.cancel(NOTIFICATION_ID)
    }

    private companion object {
        const val NOTIFICATION_ID = 1101
    }
}

private const val CHANNEL = "droidbridge_second_screen"

/** A notification that names the agent at work and carries Stop, which [pressed] delivers. */
internal fun agentNotice(
    context: Context,
    title: String,
    @StringRes folded: Int,
    @StringRes expanded: Int,
    pressed: PendingIntent,
): Notification.Builder {
    context.getSystemService(NotificationManager::class.java).createNotificationChannel(
        // Low ones have no icon in the status bar and end up at the bottom of the shade.
        NotificationChannel(
            CHANNEL, context.getString(R.string.agent_notice_channel), NotificationManager.IMPORTANCE_DEFAULT,
        ).apply { setSound(null, null) },
    )
    return Notification.Builder(context, CHANNEL)
        .setSmallIcon(R.drawable.ic_stat_droidbridge)
        .setContentTitle(title)
        .setContentText(context.getString(folded))
        .setStyle(Notification.BigTextStyle().bigText(context.getString(expanded)))
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setShowWhen(false)
        .addAction(Notification.Action.Builder(null, context.getString(R.string.second_screen_stop), pressed).build())
}
