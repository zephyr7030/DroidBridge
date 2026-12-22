package com.droidbridge.ui.product.settings

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** What the user stops an agent on the main screen with. */
data class StopControls(val button: Boolean, val volumeKeys: Boolean) {
    companion object {
        /** The committed choice, or null for `{error}` or a malformed reply. */
        fun of(reply: String): StopControls? = runCatching {
            val choice = Json.parseToJsonElement(reply).jsonObject
            StopControls(choice.flag("button"), choice.flag("volume_keys"))
        }.getOrNull()

        private fun JsonObject.flag(name: String): Boolean = getValue(name).jsonPrimitive.boolean
    }
}
