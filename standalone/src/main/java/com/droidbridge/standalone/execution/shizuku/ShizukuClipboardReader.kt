@file:SuppressLint("PrivateApi", "DiscouragedPrivateApi")

package com.droidbridge.standalone.execution.shizuku

import android.annotation.SuppressLint
import android.content.ClipData
import android.os.IBinder
import kotlin.system.exitProcess
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * Prints the clipboard as JSON, in a process of its own that runs as the shell identity. Android
 * shows the clipboard to that identity at any time, and to an App only while it is in front; the
 * Shizuku user service may run as root, which Android does not show it to either.
 */
internal object ShizukuClipboardReader {
    @JvmStatic
    fun main(arguments: Array<String>) {
        val text = read()
        val output = buildJsonObject { text?.let { put("text", it.take(MAX_CHARACTERS)) } }
        System.out.write(output.toString().encodeToByteArray())
        System.out.flush()
        exitProcess(0)
    }

    private fun read(): String? {
        val binder = Class.forName("android.os.ServiceManager").getMethod("getService", String::class.java)
            .invoke(null, "clipboard")
        val clipboard = Class.forName("android.content.IClipboard\$Stub").getMethod("asInterface", IBinder::class.java)
            .invoke(null, binder)
        // Newer versions added an attribution tag and a device id, whose default is 0.
        val method = Class.forName("android.content.IClipboard").methods.single { it.name == "getPrimaryClip" }
        val values = method.parameterTypes.mapIndexed<Class<*>, Any?> { index, type ->
            when {
                index == 0 -> SHELL_PACKAGE
                type == String::class.java -> ATTRIBUTION_TAG
                type == Int::class.javaPrimitiveType -> 0
                else -> null
            }
        }
        val clip = method.invoke(clipboard, *values.toTypedArray<Any?>()) as ClipData? ?: return null
        return if (clip.itemCount > 0) clip.getItemAt(0).text?.toString() else null
    }

    private const val SHELL_PACKAGE = "com.android.shell"

    /** Tells our clipboard accesses from those of other shell processes in Android's records. */
    private const val ATTRIBUTION_TAG = "DroidBridge"

    /** One more than the Runtime accepts, so a longer text is refused there instead of cut silently. */
    private const val MAX_CHARACTERS = 65_537
}
