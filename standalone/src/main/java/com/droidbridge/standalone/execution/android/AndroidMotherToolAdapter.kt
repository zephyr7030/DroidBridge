package com.droidbridge.standalone.execution.android

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

internal data class VisiblePackageFact(
    val packageName: String,
    val versionName: String?,
    val versionCode: Long,
    val enabled: Boolean,
    val system: Boolean,
    val launchable: Boolean,
)

/**
 * One explicit/non-broadcast Activity start. Callers never supply flags or categories;
 * the platform access adds only the S-ANDROID-006 non-Activity-context flag.
 */
internal data class ActivityStart(
    val action: String,
    val dataUri: String?,
    val packageName: String?,
    val className: String?,
    val extras: Map<String, Any>,
)

internal interface AndroidMotherToolAccess {
    /** `null` is the PackageManager `NameNotFoundException` visibility-or-absent fact. */
    fun inspectPackage(packageName: String): VisiblePackageFact?

    fun launchPackage(packageName: String)

    fun startActivity(start: ActivityStart)

    /** Returns only direct text of the first primary-clip item, else `null`. */
    fun readClipboardText(): String?

    fun writeClipboardText(text: String)

    fun clearClipboard()

    /** `{"names":{"<package>":["<name on the phone>","<English name>"]},"versions":{"<package>":"<version>"}}` */
    fun launcherFacts(): JsonObject

    /** Answers false when the user does not let it appear. */
    fun postNotification(title: String, text: String): Boolean

    fun battery(): BatteryFact
}

internal data class BatteryFact(val percent: Int, val charging: Boolean)

/** S-ANDROID-006 package, launch, intent and clipboard framework primitives. */
internal class AndroidMotherToolAdapter(
    private val access: AndroidMotherToolAccess,
    private val validatesFence: (String, Long, String) -> Boolean,
) : AndroidExecutionBridge {
    override suspend fun execute(request: AndroidExecutionRequest): AndroidExecutionResult {
        if (!validatesFence(request.runtimeEpoch, request.hostGeneration, request.runtimeInstanceId)) {
            throw AndroidExecutionException(STALE_AUTHORITY)
        }
        if (request.descriptors.isNotEmpty() || request.payload.size > MAX_PAYLOAD_BYTES) {
            throw AndroidExecutionException(INVALID_ARGUMENT)
        }
        val input = parseObject(request.payload)
        return try {
            when (request.primitive) {
                AndroidPrimitive.PackageInspect -> inspect(input)
                AndroidPrimitive.LaunchActivity -> launch(input)
                AndroidPrimitive.IntentStart -> intent(input)
                AndroidPrimitive.ClipboardRead -> {
                    input.requireKeys(emptySet())
                    val text = access.readClipboardText()
                    AndroidExecutionResult(
                        buildJsonObject { text?.let { put("text", it) } }.toString().encodeToByteArray(),
                    )
                }
                AndroidPrimitive.ClipboardWrite -> {
                    input.requireKeys(setOf("text"))
                    val text = input.string("text")
                    if (text.encodeToByteArray().size > MAX_CLIPBOARD_BYTES) {
                        throw AndroidExecutionException(INVALID_ARGUMENT)
                    }
                    access.writeClipboardText(text)
                    completed()
                }
                AndroidPrimitive.ClipboardClear -> {
                    input.requireKeys(emptySet())
                    access.clearClipboard()
                    completed()
                }
                AndroidPrimitive.LauncherFacts -> {
                    input.requireKeys(emptySet())
                    AndroidExecutionResult(access.launcherFacts().toString().encodeToByteArray())
                }
                AndroidPrimitive.NotificationPost -> {
                    input.requireKeys(setOf("title", "text"))
                    if (!access.postNotification(input.string("title"), input.string("text"))) {
                        throw AndroidExecutionException(PERMISSION_DENIED)
                    }
                    completed()
                }
                AndroidPrimitive.BatteryStatus -> {
                    input.requireKeys(emptySet())
                    val battery = access.battery()
                    AndroidExecutionResult(
                        buildJsonObject {
                            put("percent", battery.percent)
                            put("charging", battery.charging)
                        }.toString().encodeToByteArray(),
                    )
                }
                else -> throw AndroidExecutionException(UNSUPPORTED)
            }
        } catch (_: SecurityException) {
            throw AndroidExecutionException(PERMISSION_DENIED)
        }
    }

    private fun inspect(input: JsonObject): AndroidExecutionResult {
        input.requireKeys(setOf("package_name"))
        val packageName = input.packageName("package_name")
        val fact = access.inspectPackage(packageName)
        val encoded = if (fact == null) {
            buildJsonObject { put("status", "visibility_or_absent") }
        } else {
            if (fact.packageName != packageName) throw AndroidExecutionException(IO_ERROR)
            buildJsonObject {
                put("status", "visible")
                put("package", buildJsonObject {
                    put("package_name", fact.packageName)
                    fact.versionName
                        ?.takeIf { it.encodeToByteArray().size <= MAX_VERSION_NAME_BYTES }
                        ?.let { put("version_name", it) }
                    put("version_code", fact.versionCode)
                    put("enabled", fact.enabled)
                    put("system", fact.system)
                    put("launchable", fact.launchable)
                })
            }
        }
        return AndroidExecutionResult(encoded.toString().encodeToByteArray())
    }

    private fun launch(input: JsonObject): AndroidExecutionResult {
        when (val target = ActivityStartInput.launch(input)) {
            is LaunchTarget.Package -> access.launchPackage(target.packageName)
            is LaunchTarget.Component -> access.startActivity(target.start)
        }
        return completed()
    }

    private fun intent(input: JsonObject): AndroidExecutionResult {
        access.startActivity(ActivityStartInput.intent(input))
        return completed()
    }

    private fun completed() = AndroidExecutionResult(COMPLETED)

    private fun parseObject(payload: ByteArray): JsonObject = try {
        Json.parseToJsonElement(payload.decodeToString(throwOnInvalidSequence = true)).jsonObject
    } catch (_: IllegalArgumentException) {
        throw AndroidExecutionException(INVALID_ARGUMENT)
    } catch (_: CharacterCodingException) {
        throw AndroidExecutionException(INVALID_ARGUMENT)
    }

    private companion object {
        const val MAX_PAYLOAD_BYTES = 262_144
        const val MAX_CLIPBOARD_BYTES = 65_536
        const val MAX_VERSION_NAME_BYTES = 256
        const val STALE_AUTHORITY = "STALE_AUTHORITY"
        const val INVALID_ARGUMENT = "INVALID_ARGUMENT"
        const val PERMISSION_DENIED = "PERMISSION_DENIED"
        const val IO_ERROR = "IO_ERROR"
        const val UNSUPPORTED = "UNSUPPORTED"
        val COMPLETED = "{\"completed\":true}".encodeToByteArray()
    }
}
