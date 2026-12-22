package com.droidbridge.standalone.runtimehost

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.droidbridge.secondscreen.MainScreenNotice
import com.droidbridge.standalone.DroidBridgeApplication
import kotlinx.coroutines.runBlocking
import kotlin.concurrent.thread

/** The user pressed Stop in [MainScreenNotice]. */
class MainScreenStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        // A Runtime that is only starting holds the lock this waits for, and has no agent to stop.
        thread(name = "droidbridge-main-screen-stop") {
            try {
                NativeRuntime.nativeStopMainScreenAgent()
                val graph = (context.applicationContext as DroidBridgeApplication).requireRuntimeGraph()
                runBlocking { graph.mainScreenNotice.remove() }
            } finally {
                pending.finish()
            }
        }
    }
}
