package com.droidbridge.ui.product.activity

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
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
    /** By which the call is read with its whole [subject]; null in what versions up to 0.9.7 wrote. */
    val id: String? = null,
    /** Which of the things [action] can do, where that name leaves it open. */
    val step: String? = null,
    /** The command, file or app the call was about; a list has it in one line. */
    val subject: String? = null,
    val command: CommandEnd? = null,
)

/** How a command ended that was waited for; [exitCode] is null for one ended by a signal. */
data class CommandEnd(val runAs: String, val exitCode: Int?, val timedOut: Boolean, val durationMs: Long)

/** One call as last read; [gone] once it is no longer kept. */
data class EntryReading(val entry: ActivityEntry?, val gone: Boolean)

/** The calls, newest first, and when the user last cleared them; [older] when more of them are kept. */
data class ActivityLog(
    val entries: List<ActivityEntry>,
    val clearedAtEpochMs: Long? = null,
    val older: Boolean = false,
) {
    /**
     * These newest calls and, after them, what a page has [known] so far, so that it reads none of that
     * again. Where calls in between could be missing it starts over.
     */
    fun before(known: ActivityLog?): ActivityLog {
        val last = entries.lastOrNull()?.atEpochMs
        val first = known?.entries?.firstOrNull()?.atEpochMs
        if (!older || last == null || first == null || first < last || known.clearedAtEpochMs != clearedAtEpochMs) return this
        return copy(entries = entries + known.entries.filter { it.atEpochMs < last }, older = known.older)
    }

    /** These calls and the [next] page of them. */
    fun andThen(next: ActivityLog): ActivityLog =
        if (next.clearedAtEpochMs != clearedAtEpochMs) this else copy(entries = entries + next.entries, older = next.older)
}

object ActivityReplies {
    /** Null for `{error}` or a malformed reply. */
    fun log(reply: String): ActivityLog? = runCatching {
        val facts = Json.parseToJsonElement(reply).jsonObject
        ActivityLog(
            facts.getValue("entries").jsonArray.map { it.jsonObject.entry() },
            facts["cleared_at_epoch_ms"]?.let { requireNotNull((it as JsonPrimitive).longOrNull) },
            older = facts.getValue("older").jsonPrimitive.boolean,
        )
    }.getOrNull()

    fun entry(reply: String): EntryReading = runCatching {
        val facts = Json.parseToJsonElement(reply).jsonObject
        EntryReading(facts["entry"]?.jsonObject?.entry(), gone = facts["error"]?.jsonPrimitive?.content == "NOT_FOUND")
    }.getOrDefault(EntryReading(null, gone = false))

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
            taskId = optional("task_id"),
            id = optional("id"),
            step = optional("step"),
            subject = optional("subject"),
            command = get("command")?.jsonObject?.let { end ->
                CommandEnd(
                    runAs = end.string("run_as"),
                    exitCode = end["exit_code"]?.jsonPrimitive?.int,
                    timedOut = end.getValue("timed_out").jsonPrimitive.boolean,
                    durationMs = end.getValue("duration_ms").jsonPrimitive.long,
                )
            },
        )
    }

    private fun JsonObject.optional(name: String): String? = if (name in this) string(name) else null

    private fun JsonObject.string(name: String): String =
        (getValue(name) as JsonPrimitive).also { require(it.isString) }.content
}
