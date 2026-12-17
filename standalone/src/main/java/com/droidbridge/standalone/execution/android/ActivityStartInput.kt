package com.droidbridge.standalone.execution.android

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

internal sealed interface LaunchTarget {
    /** The package's launcher entry, resolved the way the home screen resolves it. */
    data class Package(val packageName: String) : LaunchTarget

    data class Component(val start: ActivityStart) : LaunchTarget
}

/**
 * The one validation of the `android` launch and intent inputs, shared by every executor that
 * starts the activity, so none of them can accept what another refuses.
 */
internal object ActivityStartInput {
    fun launch(input: JsonObject): LaunchTarget = when (input.string("operation")) {
        "package" -> {
            input.requireKeys(setOf("operation", "package_name"))
            LaunchTarget.Package(input.packageName("package_name"))
        }
        "component" -> {
            input.requireKeys(setOf("operation", "package_name", "class_name"))
            LaunchTarget.Component(
                ActivityStart(ACTION_MAIN, null, input.packageName("package_name"), input.className(), emptyMap()),
            )
        }
        else -> throw AndroidExecutionException(INVALID_ARGUMENT)
    }

    fun intent(input: JsonObject): ActivityStart = when (input.string("operation")) {
        "view" -> {
            input.requireSubset(setOf("operation", "data_uri"), setOf("package_name"))
            ActivityStart(
                action = ACTION_VIEW,
                dataUri = input.uri("data_uri"),
                packageName = input["package_name"]?.let { input.packageName("package_name") },
                className = null,
                extras = emptyMap(),
            )
        }
        "explicit_activity" -> {
            input.requireSubset(
                setOf("operation", "package_name", "class_name"),
                setOf("action", "data_uri", "extras"),
            )
            ActivityStart(
                action = input["action"]?.let { input.string("action") } ?: ACTION_MAIN,
                dataUri = input["data_uri"]?.let { input.uri("data_uri") },
                packageName = input.packageName("package_name"),
                className = input.className(),
                extras = input["extras"]?.let(::extras) ?: emptyMap(),
            )
        }
        else -> throw AndroidExecutionException(INVALID_ARGUMENT)
    }

    private fun extras(element: JsonElement): Map<String, Any> {
        val value = element as? JsonObject ?: throw AndroidExecutionException(INVALID_ARGUMENT)
        if (value.size > MAX_EXTRAS) throw AndroidExecutionException(INVALID_ARGUMENT)
        return value.mapValues { (key, extra) ->
            val size = key.encodeToByteArray().size
            if (size !in 1..MAX_EXTRA_KEY_BYTES || '\u0000' in key) {
                throw AndroidExecutionException(INVALID_ARGUMENT)
            }
            val primitive = extra as? JsonPrimitive ?: throw AndroidExecutionException(INVALID_ARGUMENT)
            when {
                primitive.isString -> primitive.content.also {
                    if (it.encodeToByteArray().size > MAX_EXTRA_STRING_BYTES || '\u0000' in it) {
                        throw AndroidExecutionException(INVALID_ARGUMENT)
                    }
                }
                primitive.booleanOrNull != null -> primitive.booleanOrNull!!
                primitive.longOrNull != null -> primitive.longOrNull!!
                else -> throw AndroidExecutionException(INVALID_ARGUMENT)
            }
        }
    }

    const val ACTION_MAIN = "android.intent.action.MAIN"
    const val ACTION_VIEW = "android.intent.action.VIEW"
    private const val MAX_CLASS_NAME_BYTES = 512
    private const val MAX_URI_BYTES = 4_096
    private const val MAX_EXTRAS = 32
    private const val MAX_EXTRA_KEY_BYTES = 128
    private const val MAX_EXTRA_STRING_BYTES = 4_096

    private fun JsonObject.className(): String = string("class_name").also {
        if (it.isEmpty() || '\u0000' in it || it.encodeToByteArray().size > MAX_CLASS_NAME_BYTES) {
            throw AndroidExecutionException(INVALID_ARGUMENT)
        }
    }

    private fun JsonObject.uri(key: String): String = string(key).also {
        if ('\u0000' in it || it.encodeToByteArray().size > MAX_URI_BYTES) {
            throw AndroidExecutionException(INVALID_ARGUMENT)
        }
    }
}

private const val INVALID_ARGUMENT = "INVALID_ARGUMENT"
private const val MAX_PACKAGE_NAME_BYTES = 255

internal fun JsonObject.requireKeys(keys: Set<String>) {
    if (this.keys != keys) throw AndroidExecutionException(INVALID_ARGUMENT)
}

internal fun JsonObject.requireSubset(required: Set<String>, optional: Set<String>) {
    if (!keys.containsAll(required) || !(required + optional).containsAll(keys)) {
        throw AndroidExecutionException(INVALID_ARGUMENT)
    }
}

internal fun JsonObject.string(key: String): String = this[key]?.jsonPrimitive
    ?.takeIf { it.isString }
    ?.contentOrNull
    ?: throw AndroidExecutionException(INVALID_ARGUMENT)

internal fun JsonObject.packageName(key: String): String = string(key).also {
    if (it.isEmpty() || '\u0000' in it || it.encodeToByteArray().size > MAX_PACKAGE_NAME_BYTES) {
        throw AndroidExecutionException(INVALID_ARGUMENT)
    }
}
