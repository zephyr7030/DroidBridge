package com.droidbridge.ui.product.activity

import com.droidbridge.ui.client.RuntimeConnection
import com.droidbridge.ui.common.answer
import com.droidbridge.ui.product.runtime.PublicResult
import com.droidbridge.ui.product.tasks.TaskFilter
import com.droidbridge.ui.product.tasks.TaskRepository
import com.droidbridge.ui.product.tasks.TaskSummary
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/**
 * What happened on this phone, as Home and the activity page both list it: running work first, then
 * the rest, newest first.
 */
data class ActivityFeed(val activeCount: Int, val rows: List<FeedRow>) {
    companion object {
        const val TASK_PAGE_LIMIT = 500
        /** Ended Tasks listed below the running ones, newest first. */
        const val ENDED_TASK_LIMIT = 50

        /**
         * [log] is read before [active] and that before [ended], so a call whose Task is listed is
         * shown as that Task only, and a Task that ends in between is in both lists, never in neither,
         * and its ended row is the newer one. Tasks outlive a cleared log, so those that began before
         * that are left out once they have ended.
         */
        fun of(log: ActivityLog, active: List<TaskSummary>, ended: List<TaskSummary>): ActivityFeed {
            val endedIds = ended.mapTo(HashSet(), TaskSummary::taskId)
            val running = active.filter { it.taskId !in endedIds }
            val over = ended.filter { log.clearedAtEpochMs == null || it.beganAt() > log.clearedAtEpochMs }
            val listed = (over + running).mapTo(HashSet(), TaskSummary::taskId)
            val alike = HashMap<String, Int>()
            // Counted from the oldest on, so that a new call changes the key of none before it.
            val called = log.entries.asReversed().map { entry ->
                val name = "${entry.atEpochMs}:${entry.tool}.${entry.action}"
                entry.atEpochMs to FeedRow.Call(entry, "$name:${alike.merge(name, 1, Int::plus)}")
            }.asReversed().filter { (_, call) -> call.entry.taskId !in listed }
            val past = over.map { it.beganAt() to FeedRow.Task(it) } + called
            return ActivityFeed(
                running.size,
                running.sortedByDescending { it.beganAt() }.map(FeedRow::Task) +
                    past.sortedByDescending { it.first }.map { it.second },
            )
        }

        private fun TaskSummary.beganAt(): Long = Instant.parse(startedAt ?: createdAt).toEpochMilli()
    }
}

sealed interface FeedRow {
    /** The same for one row in every reading, and no other row's. */
    val key: String

    data class Task(val task: TaskSummary) : FeedRow {
        override val key: String get() = task.taskId
    }

    data class Call(val entry: ActivityEntry, override val key: String) : FeedRow
}

/** What the user looks for: words that all have to be in what the list shows of a row. */
data class ActivitySearch(
    val query: String,
    /** What the list calls an operation, by `tool.action` or `tool.action.step`. */
    val names: Map<String, String>,
    /** What the list calls the agent that has no name. */
    val unnamedAgent: String,
) {
    private val words = query.lowercase().split(Regex("\\s+")).filter(String::isNotEmpty)

    /** Calls are searched by the Runtime, which has their whole text; Tasks are only listed here. */
    fun shows(task: TaskSummary): Boolean {
        val operation = "${task.tool}.${task.action}"
        val text = listOfNotNull(names[operation] ?: operation, task.agent, task.subject).joinToString("\n").lowercase()
        return words.all(text::contains)
    }
}

/**
 * The feed as last read from [log], null before its first answer; [failed] when a part could not be
 * read again.
 */
data class FeedReading(val feed: ActivityFeed?, val failed: Boolean, val log: ActivityLog?)

/** The one way to the feed, shared by every page that lists it, so that they all know what was cleared. */
class ActivityFeedReader(private val connection: RuntimeConnection, private val tasks: TaskRepository) {
    private val reading = Mutex()
    private var lastLog: ActivityLog? = null
    private var lastEnded = emptyList<TaskSummary>()

    /** The newest rows, and after them what the page has [known] of the same [search]. */
    suspend fun read(search: ActivitySearch? = null, known: ActivityLog? = null): FeedReading =
        read(search, known, { connection.activity(page(search)) }) { newest ->
            if (search == null) lastLog = newest
            newest.before(known)
        }

    /** What the page has [known] and the rows after it. */
    suspend fun older(search: ActivitySearch?, known: ActivityLog): FeedReading =
        read(search, known, { connection.activity(page(search, known.entries.last().atEpochMs)) }, known::andThen)

    suspend fun clear(): FeedReading = read(null, null, connection::clearActivity) { it.also { lastLog = it } }

    private suspend fun read(
        search: ActivitySearch?,
        known: ActivityLog?,
        request: suspend () -> String,
        join: (ActivityLog) -> ActivityLog,
    ): FeedReading = reading.withLock {
        // Off the main thread, where reading a long log would hold up the frames.
        withContext(Dispatchers.Default) {
            val calls = answer(request)?.let(ActivityReplies::log)?.let(join)
            val active = tasks.list(TaskFilter.Active, ActivityFeed.TASK_PAGE_LIMIT) as? PublicResult.Success
            val ended = tasks.list(TaskFilter.Completed, ActivityFeed.ENDED_TASK_LIMIT) as? PublicResult.Success
            ended?.let { lastEnded = it.value }
            // What is over stays as it was last read; what was running then may be over by now.
            val log = calls ?: known ?: lastLog.takeIf { search == null }
            val feed = log?.let {
                val started = it.entries.mapNotNullTo(HashSet(), ActivityEntry::taskId)
                fun found(tasks: List<TaskSummary>) =
                    if (search == null) tasks else tasks.filter { task -> task.taskId in started || search.shows(task) }
                ActivityFeed.of(it, found(active?.value.orEmpty()), found(lastEnded))
            }
            FeedReading(feed, failed = calls == null || active == null || ended == null, log)
        }
    }

    private fun page(search: ActivitySearch?, before: Long? = null) = buildJsonObject {
        before?.let { put("before_epoch_ms", it) }
        search?.let {
            put("query", it.query)
            put("unnamed_agent", it.unnamedAgent)
            putJsonObject("names") { it.names.forEach { (operation, name) -> put(operation, name) } }
        }
    }
}
