package com.droidbridge.standalone.execution.shizuku

import java.io.File
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

internal data class ShizukuGuardedPlan(
    val program: String,
    val arguments: List<String>,
    val cwd: String,
    val deadlineMs: Long,
    val stdoutLimit: Int,
    val targetUid: Int = ShizukuLaunchPolicy.SHELL_UID,
)

internal data class ShizukuGuardedInvocation(
    val primitive: String,
    val payload: ByteArray,
    val plan: ShizukuGuardedPlan,
)

internal object ShizukuGuardedPlanCodec {
    fun decodeInvocation(
        payload: ByteArray,
        guardPath: String,
        currentPackage: String? = null,
    ): ShizukuGuardedInvocation {
        require(payload.size <= MAX_PAYLOAD_BYTES)
        val value = Json.parseToJsonElement(strictUtf8(payload)) as? JsonObject
            ?: throw IllegalArgumentException("primitive invocation must be an object")
        val primitive = value.requiredString("operation")
        val inner = JsonObject(value.filterKeys { it != "operation" }).toString().toByteArray()
        return ShizukuGuardedInvocation(
            primitive,
            inner,
            decode(primitive, inner, guardPath, currentPackage),
        )
    }

    fun decode(
        primitive: String,
        payload: ByteArray,
        guardPath: String,
        currentPackage: String? = null,
    ): ShizukuGuardedPlan {
        require(payload.size <= MAX_PAYLOAD_BYTES)
        val objectValue = Json.parseToJsonElement(strictUtf8(payload)) as? JsonObject
            ?: throw IllegalArgumentException("primitive payload must be an object")
        return when (primitive) {
            "guard_probe" -> {
                requireKeys(objectValue)
                ShizukuGuardedPlan(guardPath, listOf("--probe-child"), "/", 5_000, 8_192)
            }
            "root_guard_probe" -> {
                requireKeys(objectValue)
                ShizukuGuardedPlan(
                    guardPath,
                    listOf("--probe-child"),
                    "/",
                    5_000,
                    8_192,
                    targetUid = ShizukuLaunchPolicy.ROOT_UID,
                )
            }
            "process_start" -> processStart(objectValue)
            "screen_capture" -> {
                requireKeys(objectValue)
                ShizukuGuardedPlan("/system/bin/screencap", listOf("-p"), "/", 5_000, MAX_OUTPUT_BYTES)
            }
            "input_tap" -> inputTap(objectValue)
            "input_long_press" -> inputLongPress(objectValue)
            "input_swipe" -> inputSwipe(objectValue)
            "input_key" -> inputKey(objectValue)
            "input_key_combination" -> inputKeyCombination(objectValue)
            "input_text" -> inputText(objectValue)
            "uiautomator_dump" -> uiAutomatorDump(objectValue)
            "package_list_third_party" -> packageList(objectValue, system = false)
            "package_list_system" -> packageList(objectValue, system = true)
            "package_force_stop" -> packageForceStop(objectValue, currentPackage)
            "activity_launcher_query" -> activityLauncherQuery(objectValue)
            "activity_start" -> activityStart(objectValue)
            "clipboard_read" -> {
                requireKeys(objectValue)
                ShizukuGuardedPlan(
                    "/system/bin/app_process",
                    listOf("-Djava.class.path=${apkPath(guardPath)}", "/", ShizukuClipboardReader::class.java.name),
                    "/",
                    10_000,
                    MAX_OUTPUT_BYTES,
                )
            }
            else -> throw IllegalArgumentException("unknown Shizuku primitive")
        }
    }

    /** Android installs the guard at `<install>/lib/<abi>/`, beside the App's `base.apk`. */
    private fun apkPath(guardPath: String): String {
        val install = requireNotNull(File(guardPath).parentFile?.parentFile?.parentFile) { "guard is not installed" }
        return "${install.path.replace(File.separatorChar, '/')}/base.apk"
    }

    private fun processStart(value: JsonObject): ShizukuGuardedPlan {
        val hasRunAs = "run_as" in value
        if (hasRunAs) {
            requireKeys(value, "run_as", "program", "arguments", "timeout_ms", "cwd", "max_output_bytes")
        } else {
            requireKeys(value, "program", "arguments", "timeout_ms", "cwd", "max_output_bytes")
        }
        val runAs = if (hasRunAs) value.requiredString("run_as") else "shell"
        val (targetUid, timeoutMax) = when (runAs) {
            "shell" -> ShizukuLaunchPolicy.SHELL_UID to COMMAND_MAX_TIMEOUT_MS
            "root" -> ShizukuLaunchPolicy.ROOT_UID to COMMAND_ROOT_MAX_TIMEOUT_MS
            else -> throw IllegalArgumentException("unsupported run_as identity")
        }
        val program = value.requiredString("program")
        require(program == COMMAND_PROGRAM)
        val arguments = value["arguments"] as? JsonArray
            ?: throw IllegalArgumentException("arguments must be an array")
        require(arguments.size == 2)
        var totalBytes = 0
        val decoded = arguments.map { element ->
            val argument = (element as? JsonPrimitive)
                ?.takeIf { it.isString }
                ?.content
                ?: throw IllegalArgumentException("argument must be a string")
            require('\u0000' !in argument)
            val bytes = argument.toByteArray(Charsets.UTF_8).size
            require(bytes <= COMMAND_MAX_BYTES)
            totalBytes = Math.addExact(totalBytes, bytes)
            argument
        }
        require(decoded[0] == "-c")
        require(decoded[1].isNotEmpty())
        require(totalBytes <= COMMAND_MAX_BYTES + 2)
        val cwd = value.requiredString("cwd")
        requireAbsoluteValue(cwd, 4_096)
        val timeout = value.requiredInt("timeout_ms")
        require(timeout in COMMAND_MIN_TIMEOUT_MS..timeoutMax)
        val outputBytes = value.requiredInt("max_output_bytes")
        require(outputBytes in COMMAND_MIN_OUTPUT_BYTES..COMMAND_MAX_OUTPUT_BYTES)
        return ShizukuGuardedPlan(program, decoded, cwd, timeout.toLong(), outputBytes, targetUid)
    }

    private fun inputTap(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "x", "y")
        val x = value.requiredCoordinate("x")
        val y = value.requiredCoordinate("y")
        return ShizukuGuardedPlan("/system/bin/input", listOf("tap", x, y), "/", 5_000, 8_192)
    }

    private fun inputLongPress(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "x", "y")
        val x = value.requiredCoordinate("x")
        val y = value.requiredCoordinate("y")
        return ShizukuGuardedPlan(
            "/system/bin/input",
            listOf("swipe", x, y, x, y, "500"),
            "/",
            5_000,
            8_192,
        )
    }

    private fun inputSwipe(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "x1", "y1", "x2", "y2", "duration_ms")
        val duration = value.requiredInt("duration_ms")
        require(duration in 1..10_000)
        return ShizukuGuardedPlan(
            "/system/bin/input",
            listOf(
                "swipe",
                value.requiredCoordinate("x1"),
                value.requiredCoordinate("y1"),
                value.requiredCoordinate("x2"),
                value.requiredCoordinate("y2"),
                duration.toString(),
            ),
            "/",
            (duration + 5_000).coerceAtMost(15_000).toLong(),
            8_192,
        )
    }

    private fun inputKey(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "key_code")
        val keyCode = value.requiredInt("key_code")
        require(keyCode >= 0)
        return ShizukuGuardedPlan(
            "/system/bin/input",
            listOf("keyevent", keyCode.toString()),
            "/",
            5_000,
            8_192,
        )
    }

    /** Modifier keys held while the last key is pressed; at most the four modifier pairs plus the key. */
    private fun inputKeyCombination(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "key_codes")
        val keyCodes = (value["key_codes"] as? JsonArray)
            ?.map { element ->
                (element as? JsonPrimitive)?.takeIf { !it.isString }?.intOrNull
                    ?: throw IllegalArgumentException("key code must be an integer")
            }
            ?: throw IllegalArgumentException("key_codes must be an array")
        require(keyCodes.size in 2..9 && keyCodes.all { it >= 0 })
        return ShizukuGuardedPlan(
            "/system/bin/input",
            listOf("keycombination") + keyCodes.map(Int::toString),
            "/",
            5_000,
            8_192,
        )
    }

    private fun inputText(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "text")
        val text = value.requiredString("text")
        require('\u0000' !in text && text.toByteArray(Charsets.UTF_8).size <= 8_192)
        return ShizukuGuardedPlan("/system/bin/input", listOf("text", text), "/", 5_000, 8_192)
    }

    private fun uiAutomatorDump(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "request_temp_path")
        val path = value.requiredString("request_temp_path")
        requireAbsoluteValue(path, 4_096)
        return ShizukuGuardedPlan(
            "/system/bin/uiautomator",
            listOf("dump", path),
            "/",
            15_000,
            MAX_OUTPUT_BYTES,
        )
    }

    private fun packageList(value: JsonObject, system: Boolean): ShizukuGuardedPlan {
        requireKeys(value)
        return ShizukuGuardedPlan(
            "/system/bin/cmd",
            listOf(
                "package",
                "list",
                "packages",
                if (system) "-s" else "-3",
                "--show-versioncode",
                "--user",
                "0",
            ),
            "/",
            15_000,
            MAX_OUTPUT_BYTES,
        )
    }

    private fun packageForceStop(value: JsonObject, currentPackage: String?): ShizukuGuardedPlan {
        requireKeys(value, "package_name")
        val packageName = value.requiredString("package_name")
        requirePackageName(packageName)
        require(packageName != currentPackage)
        return ShizukuGuardedPlan(
            "/system/bin/am",
            listOf("force-stop", "--user", "0", packageName),
            "/",
            15_000,
            8_192,
        )
    }

    /** Lists the package's launcher activities in the order the home screen picks the first. */
    private fun activityLauncherQuery(value: JsonObject): ShizukuGuardedPlan {
        requireKeys(value, "package_name")
        val packageName = value.requiredString("package_name")
        requirePackageName(packageName)
        return ShizukuGuardedPlan(
            "/system/bin/cmd",
            listOf(
                "package",
                "query-activities",
                "--brief",
                "--components",
                "--user",
                "current",
                "-a",
                ACTION_MAIN,
                "-c",
                CATEGORY_LAUNCHER,
                packageName,
            ),
            "/",
            15_000,
            65_536,
        )
    }

    /**
     * One activity start as the shell identity. `-W` waits until Android reports the activity
     * it displayed, which is the foreground fact the caller is given. Every value is its own
     * argument, so none is ever parsed as an option.
     */
    private fun activityStart(value: JsonObject): ShizukuGuardedPlan {
        val required = setOf("action", "extras", "launcher")
        require(value.keys.containsAll(required))
        require((required + setOf("data_uri", "package_name", "class_name")).containsAll(value.keys))
        val action = value.requiredString("action")
        require(action.isNotEmpty() && '\u0000' !in action)
        val launcher = (value["launcher"] as? JsonPrimitive)?.takeIf { !it.isString }?.booleanOrNull
            ?: throw IllegalArgumentException("launcher must be a boolean")
        val arguments = mutableListOf("start", "-W", "--user", "current", "-a", action)
        if (launcher) arguments += listOf("-c", CATEGORY_LAUNCHER)
        value["data_uri"]?.let {
            val uri = value.requiredString("data_uri")
            require('\u0000' !in uri)
            arguments += listOf("-d", uri)
        }
        val packageName = value["package_name"]?.let {
            value.requiredString("package_name").also(::requirePackageName)
        }
        val className = value["class_name"]?.let {
            value.requiredString("class_name").also { require(it.isNotEmpty() && '\u0000' !in it) }
        }
        when {
            className != null -> arguments += listOf("-n", "${requireNotNull(packageName)}/$className")
            packageName != null -> arguments += listOf("-p", packageName)
        }
        require(!launcher || className != null)
        arguments += listOf("-f", if (launcher) LAUNCHER_FLAGS else NEW_TASK_FLAGS)
        val extras = value["extras"] as? JsonObject ?: throw IllegalArgumentException("extras must be an object")
        require(extras.size <= 32)
        extras.forEach { (key, extra) ->
            require(key.isNotEmpty() && '\u0000' !in key)
            val primitive = extra as? JsonPrimitive ?: throw IllegalArgumentException("extra must be a primitive")
            arguments += when {
                primitive.isString -> listOf("--es", key, primitive.content.also { require('\u0000' !in it) })
                primitive.booleanOrNull != null -> listOf("--ez", key, primitive.content)
                primitive.longOrNull != null -> listOf("--el", key, primitive.content)
                else -> throw IllegalArgumentException("unsupported extra")
            }
        }
        return ShizukuGuardedPlan("/system/bin/am", arguments, "/", 20_000, 65_536)
    }

    private fun requireKeys(value: JsonObject, vararg expected: String) {
        require(value.keys == expected.toSet()) { "primitive payload fields are invalid" }
    }

    private fun JsonObject.requiredString(key: String): String =
        (this[key] as? JsonPrimitive)
            ?.takeIf { it.isString }
            ?.content
            ?: throw IllegalArgumentException("missing string")

    private fun JsonObject.requiredInt(key: String): Int =
        (this[key] as? JsonPrimitive)
            ?.takeIf { !it.isString }
            ?.intOrNull
            ?: throw IllegalArgumentException("missing integer")

    private fun JsonObject.requiredCoordinate(key: String): String = requiredInt(key).also {
        require(it >= 0)
    }.toString()

    private fun requireAbsoluteValue(value: String, maxBytes: Int) {
        require(value.startsWith('/') && '\u0000' !in value)
        require(value.toByteArray(Charsets.UTF_8).size <= maxBytes)
    }

    private fun requirePackageName(value: String) {
        require(value.isNotEmpty() && '\u0000' !in value)
        require(value.toByteArray(Charsets.UTF_8).size <= 255)
    }

    private fun strictUtf8(payload: ByteArray): String = try {
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(payload))
            .toString()
    } catch (error: CharacterCodingException) {
        throw IllegalArgumentException("invalid UTF-8", error)
    }

    private const val ACTION_MAIN = "android.intent.action.MAIN"
    private const val CATEGORY_LAUNCHER = "android.intent.category.LAUNCHER"

    /** What the home screen sends: `FLAG_ACTIVITY_NEW_TASK | FLAG_ACTIVITY_RESET_TASK_IF_NEEDED`. */
    private const val LAUNCHER_FLAGS = "0x10200000"
    private const val NEW_TASK_FLAGS = "0x10000000"
    private const val MAX_PAYLOAD_BYTES = 65_536
    private const val MAX_OUTPUT_BYTES = 8 * 1_024 * 1_024
    private const val COMMAND_PROGRAM = "/system/bin/sh"
    private const val COMMAND_MAX_BYTES = 32_768
    private const val COMMAND_MIN_TIMEOUT_MS = 1_000
    private const val COMMAND_MAX_TIMEOUT_MS = 150_000
    private const val COMMAND_ROOT_MAX_TIMEOUT_MS = 300_000
    private const val COMMAND_MIN_OUTPUT_BYTES = 1_024
    private const val COMMAND_MAX_OUTPUT_BYTES = 1_024 * 1_024
}
