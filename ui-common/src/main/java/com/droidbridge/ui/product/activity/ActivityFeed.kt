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

/** The feed as last read, null before its first answer; [failed] when a part could not be read again. */
data class FeedReading(val feed: ActivityFeed?, val failed: Boolean)

/** The one way to the feed, shared by every page that lists it, so that they all know what was cleared. */
class ActivityFeedReader(private val connection: RuntimeConnection, private val tasks: TaskRepository) {
    private val reading = Mutex()
    private var lastLog: ActivityLog? = null
    private var lastEnded = emptyList<TaskSummary>()

    suspend fun read(): FeedReading = read { connection.activity() }

    suspend fun clear(): FeedReading = read { connection.clearActivity() }

    private suspend fun read(log: suspend () -> String): FeedReading = reading.withLock {
        val calls = answer(log)?.let(ActivityReplies::log)?.also { lastLog = it }
        val active = tasks.list(TaskFilter.Active, ActivityFeed.TASK_PAGE_LIMIT) as? PublicResult.Success
        val ended = tasks.list(TaskFilter.Completed, ActivityFeed.ENDED_TASK_LIMIT) as? PublicResult.Success
        ended?.let { lastEnded = it.value }
        // What is over stays as it was last read; what was running then may be over by now.
        val feed = lastLog?.let {
            withContext(Dispatchers.Default) { ActivityFeed.of(it, active?.value.orEmpty(), lastEnded) }
        }
        FeedReading(feed, failed = calls == null || active == null || ended == null)
    }
}
