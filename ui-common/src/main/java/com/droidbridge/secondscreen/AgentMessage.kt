package com.droidbridge.secondscreen

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import com.droidbridge.ui.R
import java.util.concurrent.atomic.AtomicInteger

/** A notification an agent or an automation sends the user. */
object AgentMessage {
    private const val CHANNEL = "droidbridge_agent_message"
    private const val TAG = "agent_message"
    private val next = AtomicInteger()

    /** Answers false when the user does not let it appear. */
    fun post(context: Context, title: String, text: String): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL, context.getString(R.string.agent_message_channel), NotificationManager.IMPORTANCE_DEFAULT,
            ),
        )
        if (!manager.areNotificationsEnabled() ||
            manager.getNotificationChannel(CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE
        ) {
            return false
        }
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
        manager.notify(
            TAG,
            next.updateAndGet { maxOf(it + 1, (System.currentTimeMillis() / 1_000).toInt()) },
            Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_droidbridge)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setContentIntent(open?.let { PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE) })
                .setAutoCancel(true)
                .build(),
        )
        return true
    }
}
