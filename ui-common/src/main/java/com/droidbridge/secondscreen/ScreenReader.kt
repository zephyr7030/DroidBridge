package com.droidbridge.secondscreen

import android.accessibilityservice.AccessibilityServiceInfo
import android.annotation.SuppressLint
import android.app.UiAutomation
import android.os.Bundle
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.view.accessibility.AccessibilityNodeInfo
import java.lang.reflect.InvocationTargetException

/**
 * Reads the window in front on one display, as the shell or root. Only one such reader may be
 * connected on the phone, and the main screen's `DroidBridgeHierarchyChild` is one, so it is held
 * just for the read, and one that another program holds is waited for.
 */
internal class ScreenReader(private val displayId: Int, private val stopped: () -> Boolean) {
    fun <T> read(use: (CollectedHierarchy) -> T): T {
        val thread = HandlerThread("screen-reader").apply { start() }
        var connected: UiAutomation? = null
        try {
            await(BUSY_TIMEOUT_MS, BUSY_POLL_MS) {
                connected = connect(thread.looper)
                connected != null
            }
            val automation = connected ?: throw ScreenRefusal("READER_BUSY")
            automation.serviceInfo = automation.serviceInfo.apply {
                flags = flags or AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS or
                    AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS
            }
            var root: AccessibilityNodeInfo? = null
            // Android lists the windows one by one after the connection, at first often the keyboard alone.
            val focusBy = SystemClock.uptimeMillis() + FOCUS_PATIENCE_MS
            await(NODES_TIMEOUT_MS, POLL_MS) {
                val windows = automation.windowsOnAllDisplays[displayId].orEmpty()
                val front = windows.firstOrNull { it.isFocused }
                    ?: windows.firstOrNull().takeIf { SystemClock.uptimeMillis() >= focusBy }
                root = front?.root
                root != null
            }
            val front = root ?: throw ScreenRefusal("NO_APP")
            val read = collectHierarchy(front, SystemClock.elapsedRealtime() + NODES_TIMEOUT_MS)
            // Reading takes a while, and what follows may change the app.
            requireWanted()
            return use(read)
        } finally {
            connected?.let { runCatching { UiAutomation::class.java.getMethod("disconnect").invoke(it) } }
            thread.quitSafely()
        }
    }

    private fun requireWanted() {
        if (stopped()) throw ScreenRefusal(ScreenInput.STOPPED_BY_USER)
    }

    private fun await(timeoutMs: Long, pollMs: Long, condition: () -> Boolean) {
        val deadline = SystemClock.uptimeMillis() + timeoutMs
        while (true) {
            requireWanted()
            if (condition() || SystemClock.uptimeMillis() >= deadline) return
            SystemClock.sleep(pollMs)
        }
    }

    /** Null while another program is connected; Android tells that only by the message. */
    @SuppressLint("SoonBlockedPrivateApi") // The block is for apps; this runs as the shell or root.
    private fun connect(looper: Looper): UiAutomation? {
        val automation = UiAutomation::class.java
            .getDeclaredConstructor(Looper::class.java, Class.forName("android.app.IUiAutomationConnection"))
            .apply { isAccessible = true }
            .newInstance(
                looper,
                Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance(),
            )
        try {
            UiAutomation::class.java.getMethod("connect", Int::class.javaPrimitiveType)
                .invoke(automation, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES)
        } catch (error: InvocationTargetException) {
            // A refused one cannot be disconnected and would keep its own thread for good.
            runCatching {
                val field = UiAutomation::class.java.getDeclaredField("mRemoteCallbackThread")
                field.isAccessible = true
                (field.get(automation) as? HandlerThread)?.quitSafely()
            }
            val busy = generateSequence(error as Throwable) { it.cause }
                .any { it is IllegalStateException && it.message.orEmpty().contains("already registered") }
            if (busy) return null
            throw error
        }
        return automation
    }

    private companion object {
        const val POLL_MS = 40L
        const val FOCUS_PATIENCE_MS = 500L
        const val NODES_TIMEOUT_MS = 3_000L
        const val BUSY_TIMEOUT_MS = 2_000L
        const val BUSY_POLL_MS = 200L
    }
}

/** The editor that has input focus. */
internal fun CollectedHierarchy.focusedEditor(): AccessibilityNodeInfo =
    nodes.firstOrNull { it.handle.isFocused && it.handle.isEditable }?.handle ?: throw ScreenRefusal("NO_EDITOR")

/** Makes [text] all that the editor holds. */
internal fun AccessibilityNodeInfo.replaceText(text: String) {
    val arguments = Bundle().apply {
        putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
    }
    if (!performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, arguments)) throw ScreenRefusal("NOT_EDITABLE")
}

/** Puts [text] where the cursor is, as typing does, and the cursor behind it. */
internal fun AccessibilityNodeInfo.insertText(text: String) {
    // A password is read as dots, which would replace it.
    if (isPassword) throw ScreenRefusal("NOT_EDITABLE")
    val held = if (isShowingHintText) "" else this.text?.toString().orEmpty()
    val typed = typedInto(held, textSelectionStart, textSelectionEnd, text)
    replaceText(typed.text)
    performAction(
        AccessibilityNodeInfo.ACTION_SET_SELECTION,
        Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, typed.cursor)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, typed.cursor)
        },
    )
}

data class TypedText(val text: String, val cursor: Int)

/** An editor that tells no selection, which is -1, is typed into at its end. */
fun typedInto(held: String, start: Int, end: Int, text: String): TypedText {
    val known = start in 0..held.length && end in 0..held.length
    val from = if (known) minOf(start, end) else held.length
    val to = if (known) maxOf(start, end) else held.length
    return TypedText(held.substring(0, from) + text + held.substring(to), from + text.length)
}
