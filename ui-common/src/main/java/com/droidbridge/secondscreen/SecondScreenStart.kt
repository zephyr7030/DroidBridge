package com.droidbridge.secondscreen

import java.io.File
import java.io.IOException

/**
 * Whether the small window first appears as its tab at the edge. Its file exists while it does: the
 * settings page and the window can be in different processes of the App.
 */
class SecondScreenStart(appFiles: File) {
    private val file = File(appFiles, "second_screen_collapsed")

    val collapsed: Boolean get() = file.exists()

    /** Returns whether it is so now. */
    fun set(collapsed: Boolean): Boolean {
        try {
            if (collapsed) file.createNewFile() else file.delete()
        } catch (_: IOException) {
            return false
        }
        return this.collapsed == collapsed
    }
}
