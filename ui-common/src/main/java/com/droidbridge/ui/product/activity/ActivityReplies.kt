package com.droidbridge.ui.product.activity

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull

enum class ActivityOutcome { Completed, Failed, Unknown }

/** One call an agent made; no agent stands for Local MCP, which knows no names. */
data class ActivityEntry(
    val atEpochMs: Long,
    val agent: String?,
    val tool: String,
    val action: String,
    val outcome: ActivityOutcome,
    /** The Task the call started, which tells how the work itself ended. */
    val taskId: String? = null,
)

/** The calls, newest first, and when the user last cleared them. */
data class ActivityLog(val entries: List<ActivityEntry>, val clearedAtEpochMs: Long? = null)

object ActivityReplies {
    /** Null for `{error}` or a malformed reply. */
    fun log(reply: String): ActivityLog? = runCatching {
        val facts = Json.parseToJsonElement(reply).jsonObject
        ActivityLog(
            facts.getValue("entries").jsonArray.map { it.jsonObject.entry() },
            facts["cleared_at_epoch_ms"]?.let { requireNotNull((it as JsonPrimitive).longOrNull) },
        )
    }.getOrNull()

    private fun JsonObject.entry(): ActivityEntry {
        val operation = string("operation")
        return ActivityEntry(
            atEpochMs = requireNotNull((getValue("at_epoch_ms") as JsonPrimitive).longOrNull),
            agent = if (getValue("agent") is JsonNull) null else string("agent"),
            tool = operation.substringBefore('.'),
            action = operation.substringAfter('.'),
            outcome = when (string("outcome")) {
                "completed" -> ActivityOutcome.Completed
                "failed" -> ActivityOutcome.Failed
                "unknown" -> ActivityOutcome.Unknown
                else -> error("outcome")
            },
            taskId = if ("task_id" in this) string("task_id") else null,
        )
    }

    private fun JsonObject.string(name: String): String =
        (getValue(name) as JsonPrimitive).also { require(it.isString) }.content
}
