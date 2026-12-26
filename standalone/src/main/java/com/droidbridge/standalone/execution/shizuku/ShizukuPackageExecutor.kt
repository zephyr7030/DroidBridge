package com.droidbridge.standalone.execution.shizuku

import com.droidbridge.standalone.execution.android.ActivityStart
import com.droidbridge.standalone.execution.android.ActivityStartInput
import com.droidbridge.standalone.execution.android.AndroidExecutionRequest
import com.droidbridge.standalone.execution.android.AndroidExecutionResult
import com.droidbridge.standalone.execution.android.LaunchTarget
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import java.util.UUID
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.json.JSONArray
import org.json.JSONObject

/**
 * S-SHIZUKU-006 package primitive. It returns the exact user-0 inventory, performs force-stop,
 * and starts activities as the shell identity; public paging, inspection and routing stay in the
 * shared Runtime.
 */
internal class ShizukuPackageExecutor(
    private val packageName: String,
    private val guardExecutor: ShizukuGuardExecutor,
    private val phoneLocked: () -> Boolean,
) {
    suspend fun execute(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult {
        if (request.descriptors.isNotEmpty()) throw ShizukuExecutionException("INVALID_ARGUMENT")
        val input = try {
            JSONObject(strictUtf8(request.payload))
        } catch (_: org.json.JSONException) {
            throw ShizukuExecutionException("INVALID_ARGUMENT")
        }
        return when (requiredString(input, "operation")) {
            "inventory" -> inventory(candidate, request, input)
            "force_stop" -> forceStop(candidate, request, input)
            "install" -> install(candidate, request, input)
            "launch" -> launch(candidate, request)
            "start_intent" -> startIntent(candidate, request)
            "clipboard_read" -> clipboardRead(candidate, request, input)
            else -> throw ShizukuExecutionException("INVALID_ARGUMENT")
        }
    }

    private suspend fun launch(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult = when (val target = ActivityStartInput.launch(nestedInput(request, "launch"))) {
        is LaunchTarget.Package -> {
            val query = guardExecutor.execute(
                candidate,
                request,
                UUID.randomUUID().toString(),
                "activity_launcher_query",
                JSONObject().put("package_name", target.packageName).toString().toByteArray(),
            )
            requireExited(query)
            val className = ActivityStartOutput
                .launcherClass(target.packageName, query.optInt("exit_code", -1), output(query, "stdout"))
                .getOrThrow()
            startActivity(
                candidate,
                request,
                ActivityStart(ActivityStartInput.ACTION_MAIN, null, target.packageName, className, emptyMap()),
                launcher = true,
            )
        }
        is LaunchTarget.Component -> startActivity(candidate, request, target.start, launcher = false)
    }

    private suspend fun startIntent(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
    ): AndroidExecutionResult =
        startActivity(candidate, request, ActivityStartInput.intent(nestedInput(request, "intent")), launcher = false)

    private suspend fun startActivity(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        start: ActivityStart,
        launcher: Boolean,
    ): AndroidExecutionResult {
        val payload = buildJsonObject {
            put("action", start.action)
            start.dataUri?.let { put("data_uri", it) }
            start.packageName?.let { put("package_name", it) }
            start.className?.let { put("class_name", it) }
            put("extras", buildJsonObject {
                start.extras.forEach { (key, value) ->
                    when (value) {
                        is String -> put(key, value)
                        is Boolean -> put(key, value)
                        is Long -> put(key, value)
                        else -> throw ShizukuExecutionException("INVALID_ARGUMENT")
                    }
                }
            })
            put("launcher", launcher)
        }
        val result = guardExecutor.execute(
            candidate,
            request,
            UUID.randomUUID().toString(),
            "activity_start",
            payload.toString().toByteArray(),
        )
        requireExited(result)
        val outcome = ActivityStartOutput.start(
            result.optInt("exit_code", -1),
            output(result, "stdout"),
            output(result, "stderr"),
        )
        val reply = when (outcome) {
            is ActivityStartOutput.Outcome.Refused -> throw ShizukuExecutionException(outcome.code)
            ActivityStartOutput.Outcome.Unobserved -> JSONObject().put("phone_locked", phoneLocked())
            is ActivityStartOutput.Outcome.Displayed -> JSONObject().put(
                "foreground",
                JSONObject()
                    .put("package_name", outcome.activity.packageName)
                    .put("class_name", outcome.activity.className),
            ).put("phone_locked", phoneLocked())
        }
        return AndroidExecutionResult(reply.toString().toByteArray())
    }

    private suspend fun clipboardRead(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        input: JSONObject,
    ): AndroidExecutionResult {
        requireJsonKeys(input, setOf("operation"))
        val result = guardExecutor.execute(
            candidate,
            request,
            UUID.randomUUID().toString(),
            "clipboard_read",
            "{}".toByteArray(),
        )
        requireExited(result)
        if (result.optInt("exit_code", -1) != 0) throw ShizukuExecutionException("EXECUTION_FAILED")
        return AndroidExecutionResult(output(result, "stdout").toByteArray())
    }

    private fun nestedInput(request: AndroidExecutionRequest, key: String): JsonObject {
        val value = try {
            Json.parseToJsonElement(strictUtf8(request.payload)) as? JsonObject
        } catch (_: IllegalArgumentException) {
            null
        } ?: throw ShizukuExecutionException("INVALID_ARGUMENT")
        if (value.keys != setOf("operation", key)) throw ShizukuExecutionException("INVALID_ARGUMENT")
        return value[key] as? JsonObject ?: throw ShizukuExecutionException("INVALID_ARGUMENT")
    }

    /** A start the guard ended before `am` exited may still have happened. */
    private fun requireExited(result: JSONObject) {
        when (result.getString("cause")) {
            "exited" -> Unit
            "timeout" -> throw ShizukuExecutionException("TIMEOUT")
            else -> throw ShizukuExecutionException("EXECUTION_FAILED")
        }
    }

    private fun output(result: JSONObject, stream: String): String {
        if (result.getBoolean("${stream}_truncated")) throw ShizukuExecutionException("IO_ERROR")
        return try {
            strictUtf8(java.util.Base64.getDecoder().decode(result.getString("${stream}_base64")))
        } catch (_: ShizukuExecutionException) {
            throw ShizukuExecutionException("IO_ERROR")
        }
    }

    private suspend fun inventory(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        input: JSONObject,
    ): AndroidExecutionResult {
        requireJsonKeys(input, setOf("operation", "include_system"))
        val includeSystem = input.opt("include_system") as? Boolean
            ?: throw ShizukuExecutionException("INVALID_ARGUMENT")
        val thirdParty = inventoryPart(candidate, request, "package_list_third_party", false)
        val facts = if (includeSystem) {
            val merged = linkedMapOf<String, ShizukuPackageFact>()
            (thirdParty + inventoryPart(candidate, request, "package_list_system", true)).forEach { fact ->
                val previous = merged.putIfAbsent(fact.packageName, fact)
                if (previous != null && previous != fact) throw ShizukuExecutionException("IO_ERROR")
            }
            merged.values.sortedBy(ShizukuPackageFact::packageName)
        } else {
            thirdParty
        }
        return AndroidExecutionResult(
            JSONObject()
                .put("packages", JSONArray().apply { facts.forEach { put(it.toJson()) } })
                .toString()
                .toByteArray(),
        )
    }

    private suspend fun forceStop(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        input: JSONObject,
    ): AndroidExecutionResult {
        requireJsonKeys(input, setOf("operation", "package_name"))
        val targetPackage = requiredString(input, "package_name").also(::requirePackageName)
        if (targetPackage == packageName) throw ShizukuExecutionException("INVALID_ARGUMENT")
        val payload = JSONObject().put("package_name", targetPackage).toString().toByteArray()
        val result = guardExecutor.execute(
            candidate,
            request,
            UUID.randomUUID().toString(),
            "package_force_stop",
            payload,
        )
        if (result.optInt("exit_code", -1) != 0 || result.getString("cause") != "exited") {
            throw ShizukuExecutionException("EXECUTION_FAILED")
        }
        return AndroidExecutionResult("{\"completed\":true}".toByteArray())
    }

    /** How Android's installer ended and what it printed, which the Runtime reads. */
    private suspend fun install(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        input: JSONObject,
    ): AndroidExecutionResult {
        requireJsonKeys(input, setOf("operation", "path"))
        val result = guardExecutor.execute(
            candidate,
            request,
            UUID.randomUUID().toString(),
            "package_install",
            JSONObject().put("path", requiredString(input, "path")).toString().toByteArray(),
        )
        requireExited(result)
        return AndroidExecutionResult(
            JSONObject()
                .put("exit_code", result.optInt("exit_code", -1))
                .put("output", output(result, "stdout") + "\n" + output(result, "stderr"))
                .toString()
                .toByteArray(),
        )
    }

    private suspend fun inventoryPart(
        candidate: ShizukuSessionLease,
        request: AndroidExecutionRequest,
        primitive: String,
        system: Boolean,
    ): List<ShizukuPackageFact> {
        val result = guardExecutor.execute(
            candidate,
            request,
            UUID.randomUUID().toString(),
            primitive,
            "{}".toByteArray(),
        )
        if (result.optInt("exit_code", -1) != 0 || result.getString("cause") != "exited") {
            throw ShizukuExecutionException("IO_ERROR")
        }
        if (result.getBoolean("stdout_truncated")) throw ShizukuExecutionException("IO_ERROR")
        val stdout = try {
            strictUtf8(java.util.Base64.getDecoder().decode(result.getString("stdout_base64")))
        } catch (_: ShizukuExecutionException) {
            throw ShizukuExecutionException("IO_ERROR")
        }
        return runCatching { ShizukuPackageParser.parse(stdout.lineSequence().toList(), system) }
            .getOrElse { throw ShizukuExecutionException("IO_ERROR") }
    }

    private fun ShizukuPackageFact.toJson(): JSONObject = JSONObject()
        .put("package_name", packageName)
        .put("version_code", versionCode)
        .put("system", system)
        .put("code_path", codePath)

    private fun requireJsonKeys(value: JSONObject, required: Set<String>) {
        if (value.keys().asSequence().toSet() != required) {
            throw ShizukuExecutionException("INVALID_ARGUMENT")
        }
    }

    private fun requiredString(value: JSONObject, key: String): String =
        (value.opt(key) as? String) ?: throw ShizukuExecutionException("INVALID_ARGUMENT")

    private fun requirePackageName(value: String) {
        if (value.isEmpty() || ' ' in value || value.toByteArray().size > 255) {
            throw ShizukuExecutionException("INVALID_ARGUMENT")
        }
    }

    private fun strictUtf8(payload: ByteArray): String = try {
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(payload))
            .toString()
    } catch (error: CharacterCodingException) {
        throw ShizukuExecutionException("INVALID_ARGUMENT")
    }
}
