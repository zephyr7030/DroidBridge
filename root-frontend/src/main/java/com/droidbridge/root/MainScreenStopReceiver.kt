package com.droidbridge.root

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import com.droidbridge.secondscreen.MainScreenNotice
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/** The user pressed Stop in [MainScreenNotice]; it stays until the daemon has stopped the agent. */
class MainScreenStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        val graph = (context.applicationContext as RootApplication).graph
        CoroutineScope(Dispatchers.Default).launch {
            try {
                graph.connection.stopMainScreenAgent()
                graph.mainScreenNotice.remove()
            } catch (error: Exception) {
                Log.w("DroidBridge", "the agent was not stopped", error)
            } finally {
                pending.finish()
            }
        }
    }
}
