package com.droidbridge.secondscreen

import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.system.Os
import android.widget.TextView
import com.droidbridge.ui.R
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask

/**
 * All that the second screen needs for Android 13 alone. Once `minSdk` is 34, delete this file,
 * `strings_android13.xml` and the calls the compiler then reports; nothing else depends on them.
 */
internal object Android13SecondScreen {
    private val applies = Build.VERSION.SDK_INT == Build.VERSION_CODES.TIRAMISU

    /** The two came with Android 14. Without them an agent's step can take the user's keyboard, which [note] tells. */
    fun flags(required: List<String>): List<String> =
        if (applies) required - setOf("OWN_FOCUS", "STEAL_TOP_FOCUS_DISABLED") else required

    /**
     * Android 13 lets only the owner of a package create a display, and root owns none, so root does
     * it as the shell. Binder tells the identity of the main thread, whichever thread calls.
     */
    fun <T> create(display: () -> T): T {
        if (!applies || Process.myUid() != Process.ROOT_UID) return display()
        val task = FutureTask {
            Os.seteuid(Process.SHELL_UID)
            try {
                display()
            } finally {
                Os.seteuid(Process.ROOT_UID)
            }
        }
        check(Handler(Looper.getMainLooper()).post(task)) { "the main thread has ended" }
        try {
            return task.get()
        } catch (error: ExecutionException) {
            throw error.cause ?: error
        }
    }

    /** Fills [view] for the small window; null where there is nothing to tell. */
    fun note(view: TextView): TextView? = view.takeIf { applies }?.apply { setText(R.string.second_screen_android13) }
}
