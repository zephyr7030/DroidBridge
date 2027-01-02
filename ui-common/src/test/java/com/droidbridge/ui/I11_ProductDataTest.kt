package com.droidbridge.ui

import com.droidbridge.ui.product.settings.StopControls
import com.droidbridge.ui.product.runtime.PublicResult
import com.droidbridge.ui.product.about.ProductInfo
import com.droidbridge.ui.product.activity.ActivityEntry
import com.droidbridge.ui.product.activity.ActivityOutcome
import com.droidbridge.secondscreen.SecondScreenStart
import com.droidbridge.ui.product.activity.ActivityReplies
import com.droidbridge.ui.product.activity.CommandEnd
import com.droidbridge.ui.product.activity.EntryReading
import com.droidbridge.ui.product.diagnostics.DiagnosticsExport
import com.droidbridge.ui.product.diagnostics.FaultFileStatus
import com.droidbridge.ui.product.home.AgentConnections
import com.droidbridge.ui.product.home.ConnectedAgent
import com.droidbridge.ui.product.home.ConnectionUse
import com.droidbridge.ui.product.home.ConnectionUse.Blocked
import com.droidbridge.ui.product.home.ConnectionUse.InUse
import com.droidbridge.ui.product.home.ConnectionUse.Off
import com.droidbridge.ui.product.home.ConnectionUse.Paused
import com.droidbridge.ui.product.home.ConnectionUse.Starting
import com.droidbridge.ui.product.home.ConnectionUse.Unread
import com.droidbridge.ui.product.home.ConnectionUse.Waiting
import com.droidbridge.ui.product.activity.ActivityFeed
import com.droidbridge.ui.product.activity.ActivitySearch
import com.droidbridge.ui.product.activity.ActivityLog
import com.droidbridge.ui.product.activity.FeedRow
import com.droidbridge.ui.product.home.HomeProjection
import com.droidbridge.ui.product.home.HomeStatus
import com.droidbridge.ui.product.maintenance.MaintenanceBlocker
import com.droidbridge.ui.product.maintenance.MaintenanceReplies
import com.droidbridge.ui.product.tasks.TaskFilter
import com.droidbridge.ui.product.tasks.TaskPresentation
import com.droidbridge.ui.product.tasks.TaskRepository
import com.droidbridge.ui.product.tasks.TaskSnapshot
import java.io.File
import java.nio.file.Files
import java.time.Instant
import java.time.ZoneId
import java.util.Locale
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import com.droidbridge.ui.client.CapabilityRow
import com.droidbridge.ui.client.ClientState
import com.droidbridge.ui.client.RuntimeReadiness
import com.droidbridge.ui.client.RuntimeSnapshot
import com.droidbridge.ui.client.CapabilityRowKey
import com.droidbridge.ui.client.CapabilityRowState
import com.droidbridge.ui.client.pending
import com.droidbridge.ui.home.HomeUiState
import com.droidbridge.ui.home.agentConnections
import com.droidbridge.ui.home.pausedIn
import com.droidbridge.ui.home.strandedClearError
import com.droidbridge.ui.product.mcp.TunnelRuntimeState
import com.droidbridge.ui.product.mcp.CloudflareSetup
import com.droidbridge.ui.product.mcp.McpListenerState
import com.droidbridge.ui.product.mcp.McpSettingsReplies
import com.droidbridge.ui.product.mcp.McpSettingsView
import com.droidbridge.ui.product.mcp.RemoteReplies
import com.droidbridge.ui.product.mcp.TunnelSettingsReplies
import com.droidbridge.ui.product.mcp.completedAddress
import com.droidbridge.ui.product.tasks.TaskSummary

class I11_ProductDataTest {
    @Test
    fun I11_G02_taskFiltersMapExactlyToCanonicalStateSets() = runBlocking {
        assertEquals(listOf("created", "queued", "running"), TaskFilter.Active.states)
        assertEquals(listOf("completed", "failed", "cancelled", "interrupted"), TaskFilter.Completed.states)

        val sent = mutableListOf<String>()
        val repository = TaskRepository(submit = { envelope ->
            sent += envelope.decodeToString()
            """{"protocol_version":1,"request_id":"r","outcome":"success","result":{"tasks":[
                {"task_id":"t1","state":"running","tool":"command","action":"run","created_at":"2026-09-15T08:00:00.000Z","started_at":"2026-09-15T08:00:01.000Z"}
            ]}}""".encodeToByteArray()
        }, requestIds = { "99500000-0000-4000-8000-000000000001" })

        val listed = repository.list(TaskFilter.Completed) as PublicResult.Success
        assertEquals("t1", listed.value.single().taskId)
        val ended = Json.parseToJsonElement(sent[0]).jsonObject.getValue("payload").jsonObject.getValue("input").jsonObject
        assertEquals(TaskFilter.Completed.states, ended.getValue("states").jsonArray.map { it.jsonPrimitive.content })

        repository.list(TaskFilter.Active, limit = 500)
        val input = Json.parseToJsonElement(sent[1]).jsonObject.getValue("payload").jsonObject.getValue("input").jsonObject
        assertEquals(listOf("created", "queued", "running"), input.getValue("states").jsonArray.map { it.jsonPrimitive.content })
        assertEquals(500, input.getValue("limit").jsonPrimitive.content.toInt())
    }

    @Test
    fun I11_G02_cancelIsVisibleExactlyForActiveStatesWithoutARecordedRequest() {
        for (state in listOf("created", "queued", "running")) {
            assertTrue(state, TaskPresentation.cancellable(snapshot(state, cancelRequested = false)))
            assertFalse(state, TaskPresentation.cancellable(snapshot(state, cancelRequested = true)))
        }
        for (state in listOf("completed", "failed", "cancelled", "interrupted")) {
            assertFalse(state, TaskPresentation.cancellable(snapshot(state, cancelRequested = false)))
        }
    }

    @Test
    fun I11_G05_taskDetailValuesAreTheOwnerOutputsVerbatim() = runBlocking {
        val repository = TaskRepository(submit = {
            """{"protocol_version":1,"request_id":"r","outcome":"success","result":{
                "task_id":"t2","state":"completed","tool":"command","action":"run","created_at":"2026-09-15T08:00:00.000Z",
                "cancel_requested":false,"execution_class":"app",
                "result":{"exit_code":0,"stdout_ref":"dbref:stdout:a","image_ref":"dbref:image:b","stderr":"","data_ref":null}
            }}""".encodeToByteArray()
        })
        val fetched = (repository.get("t2") as PublicResult.Success).value
        assertEquals("app", fetched.executionClass)
        assertEquals(listOf("dbref:stdout:a", "dbref:image:b"), TaskPresentation.outputRefs(fetched.result))
        assertEquals(
            "{\n  \"exit_code\": 0,\n  \"stdout_ref\": \"dbref:stdout:a\",\n  \"image_ref\": \"dbref:image:b\",\n  \"stderr\": \"\",\n  \"data_ref\": null\n}",
            TaskPresentation.prettyJson(requireNotNull(fetched.result)),
        )
        assertEquals("{}", TaskPresentation.prettyJson(buildJsonObject { }))
        // The zone conversion and medium localized style are asserted; the separator before the day
        // period is JDK locale data (a plain, no-break or narrow no-break space), so it is normalized.
        assertEquals(
            "Sep 15, 2026, 4:00:00 PM",
            TaskPresentation.formatInstant("2026-09-15T08:00:00.000Z", ZoneId.of("Asia/Shanghai"), Locale.US)
                .replace(' ', ' ')
                .replace(' ', ' '),
        )

        // A Runtime public error is carried as its code; nothing is fabricated.
        val failing = TaskRepository(submit = {
            """{"protocol_version":1,"request_id":"r","outcome":"error","error":{"code":"NOT_FOUND","operation":"task_control.get","retryable":false}}""".encodeToByteArray()
        })
        assertEquals("NOT_FOUND", (failing.get("t9") as PublicResult.Failure).error.code)
        val unavailable = TaskRepository(submit = { error("unbound") })
        assertEquals("RUNTIME_UNAVAILABLE", (unavailable.cancel("t9") as PublicResult.Failure).error.code)
    }

    @Test
    fun I11_G06_homeUpdateSlotDefaultsToNoNewerVersionAndOnlyObservedMismatch() {
        val compatible = HomeProjection.updateSlot(mapOf("protocol" to "compatible", "store_schema" to "unknown"))
        assertFalse(compatible.newerVersionAvailable)
        assertFalse(compatible.visible)
        val mismatch = HomeProjection.updateSlot(mapOf("protocol" to "incompatible", "store_schema" to "compatible"))
        assertFalse(mismatch.newerVersionAvailable)
        assertTrue(mismatch.componentMismatch && mismatch.visible)
        assertFalse(HomeProjection.updateSlot(emptyMap()).visible)

        assertEquals("12", HomeProjection.countLabel(12, ActivityFeed.TASK_PAGE_LIMIT))
        assertEquals("499", HomeProjection.countLabel(499, 500))
        assertEquals("500+", HomeProjection.countLabel(500, 500))
    }

    @Test
    fun a_connection_that_is_on_but_does_not_run_says_so() {
        val on = REMOTE_OFF.copy(configured = true, enabled = true)
        assertEquals(Off, HomeProjection.use(REMOTE_OFF))
        assertEquals(Starting, HomeProjection.use(on.copy(state = "starting")))
        for (state in listOf("needs_login", "funnel_unavailable", "failed", "route_mismatch")) {
            assertEquals(state, Blocked, HomeProjection.use(on.copy(state = state)))
        }
        assertEquals(Waiting, HomeProjection.use(on.copy(state = "running")))
        assertEquals(Blocked, HomeProjection.use(TUNNEL_OFF.copy(state = TunnelRuntimeState.Failed)))
        assertEquals(Starting, HomeProjection.use(TUNNEL_OFF.copy(state = TunnelRuntimeState.Connecting)))
        val mcp = McpSettingsView(true, McpListenerState.Failed, "port", "http://127.0.0.1:8765/mcp")
        assertEquals(Blocked, HomeProjection.use(mcp))
        assertEquals(Off, HomeProjection.use(mcp.copy(enabled = false)))
    }

    @Test
    fun a_connection_that_could_not_be_reread_no_longer_counts_as_connected() {
        val mcp = McpSettingsView(false, McpListenerState.Stopped, null, "http://127.0.0.1:8765/mcp")
        val off = HomeUiState(mcp = mcp, tunnel = TUNNEL_OFF, remote = REMOTE_OFF)
        val waiting = off.copy(mcp = mcp.copy(enabled = true, listener = McpListenerState.Running))
        assertEquals(AgentConnections(Off, Off, Waiting), waiting.agentConnections())
        val running = waiting.copy(mcp = waiting.mcp?.copy(lastCallEpochMs = 1))
        assertEquals(AgentConnections(Off, Off, InUse), running.agentConnections())
        // The feed is its own fact: without it the connection is still known.
        assertEquals(AgentConnections(Off, Off, InUse), running.copy(feedFailed = true).agentConnections())
        assertEquals(AgentConnections(Off, Off, Unread), running.copy(mcpFailed = true).agentConnections())
        // Enabled but not bound yet is not a live connection.
        assertEquals(AgentConnections(Off, Off, Starting), off.copy(mcp = mcp.copy(enabled = true)).agentConnections())
        assertNull(HomeUiState().agentConnections())
        assertEquals(
            listOf(ConnectedAgent.RemoteAccess, ConnectedAgent.LocalMcp),
            AgentConnections(remote = InUse, tunnel = Off, mcp = InUse).those(InUse),
        )
    }

    @Test
    fun a_task_that_ends_between_the_two_reads_is_listed_once_as_ended() {
        fun task(id: String, state: String) = TaskSummary(id, state, "command", "run", "2026-12-19T00:00:00Z", null)
        val feed = ActivityFeed.of(
            ActivityLog(emptyList()),
            active = listOf(task("a", "running"), task("b", "running")),
            ended = listOf(task("b", "completed"), task("c", "completed")),
        )
        assertEquals(1, feed.activeCount)
        assertEquals(
            listOf("a" to "running", "b" to "completed", "c" to "completed"),
            feed.rows.map { (it as FeedRow.Task).task.run { taskId to state } },
        )
    }

    @Test
    fun the_feed_lists_calls_and_tasks_newest_first_and_a_call_that_became_a_task_once() {
        fun task(id: String, state: String, second: Int) =
            TaskSummary(id, state, "command", "run", "1970-01-01T00:00:0$second.000Z", null)
        fun call(second: Long, action: String, taskId: String? = null) =
            ActivityEntry(second * 1_000, "Gemini", "visual", action, ActivityOutcome.Completed, taskId)
        fun rows(calls: List<ActivityEntry>, clearedAt: Long? = null) = ActivityFeed.of(
            ActivityLog(calls, clearedAt),
            active = listOf(task("running", "running", 1)), ended = listOf(task("done", "completed", 4)),
        ).rows
        val calls = listOf(
            call(5, "interact"), call(5, "interact"), call(4, "sequence", taskId = "done"),
            call(3, "observe"), call(1, "sequence", taskId = "running"), call(0, "sequence", taskId = "forgotten"),
        )
        val shown = rows(calls)
        assertEquals(
            listOf("running", "interact", "interact", "done", "observe", "sequence"),
            shown.map { if (it is FeedRow.Task) it.key else (it as FeedRow.Call).entry.action },
        )
        assertEquals(shown.size, shown.map(FeedRow::key).toSet().size)
        // A newer call leaves the keys of the ones before it alone.
        val later = rows(listOf(call(5, "interact")) + calls)
        assertEquals(shown.map(FeedRow::key).toSet(), later.map(FeedRow::key).toSet() - "5000:visual.interact:3")
        // A cleared log takes what had ended with it; work still running stays.
        assertEquals(listOf("running"), rows(emptyList(), clearedAt = 5_000).map(FeedRow::key))
        assertEquals(listOf("running", "done"), rows(emptyList(), clearedAt = 3_000).map(FeedRow::key))
    }

    @Test
    fun a_page_keeps_what_it_knew_of_the_log_unless_calls_in_between_could_be_missing() {
        fun log(times: LongProgression, older: Boolean, clearedAt: Long? = null) = ActivityLog(
            times.map { ActivityEntry(it, null, "visual", "observe", ActivityOutcome.Completed) }, clearedAt, older,
        )
        fun ActivityLog.times() = entries.map(ActivityEntry::atEpochMs)
        val known = log(9L downTo 5L, older = true).andThen(log(4L downTo 1L, older = false))
        assertEquals((9L downTo 1L).toList(), known.times())
        assertEquals(false, known.older)
        // Two new calls push two off the newest page, which the page knows already.
        val later = log(11L downTo 7L, older = true).before(known)
        assertEquals((11L downTo 1L).toList(), later.times())
        assertEquals(false, later.older)
        val apart = log(20L downTo 16L, older = true)
        assertEquals(apart, apart.before(known))
        val cleared = log(11L downTo 7L, older = true, clearedAt = 6)
        assertEquals(cleared, cleared.before(known))
        assertEquals(known, known.andThen(log(0L downTo 0L, older = false, clearedAt = 6)))
        assertEquals(apart, apart.before(null))
    }

    @Test
    fun a_search_finds_a_task_by_its_name_agent_or_subject() {
        val task = TaskSummary("a", "completed", "command", "run", "2026-12-19T00:00:00Z", null, "Gemini", "df -h /data")
        fun found(query: String) = ActivitySearch(query, mapOf("command.run" to "运行命令"), "本地 MCP").shows(task)
        for (query in listOf("运行 DF", "gemini", "  /data  ")) assertTrue(query, found(query))
        for (query in listOf("command", "df claude")) assertEquals(query, false, found(query))
    }

    @Test
    fun clearing_stranded_work_succeeds_only_on_a_reply_that_says_so() {
        assertNull(strandedClearError("""{"cleared":2}"""))
        assertEquals("STORE_UNAVAILABLE", strandedClearError("""{"code":"STORE_UNAVAILABLE"}"""))
        assertEquals("INTERNAL_ERROR", strandedClearError("not json"))
        assertEquals("CAPABILITY_UNAVAILABLE", strandedClearError(null))
    }

    @Test
    fun a_row_without_a_step_to_offer_still_counts_as_not_in_order() {
        val outdated = CapabilityRow(CapabilityRowKey.RootBackend, CapabilityRowState.UpdateRequired)
        val rows = listOf(
            CapabilityRow(CapabilityRowKey.Runtime, CapabilityRowState.Starting),
            outdated,
            CapabilityRow(CapabilityRowKey.BackgroundKeeper, CapabilityRowState.KeptByModule),
        )
        assertEquals(listOf(outdated), rows.pending())
    }

    @Test
    fun cloudflareSetupTakesWhatTheUserHasAtHand() {
        val token = "eyJhIjoiYSIsInQiOiJ0IiwicyI6ImMyVmpjbVYwIn0="
        for (pasted in listOf(
            token,
            "sudo cloudflared service install $token\n",
            "cloudflared tunnel --no-autoupdate run --token=$token",
            "docker run cloudflare/cloudflared:latest tunnel run --token \"$token\"",
        )) {
            assertEquals(token, CloudflareSetup.token(pasted))
        }
        assertEquals(null, CloudflareSetup.token("55717e14-d029-4789-a015-03a17a327b3f"))

        assertEquals("https://phone.example.com", completedAddress(" example.com/ ", cloudflare = true))
        assertEquals("https://phone.example.com.cn", completedAddress("example.com.cn", cloudflare = true))
        assertEquals("https://phone.example.com.cn", completedAddress("Example.COM.CN", cloudflare = true))
        assertEquals("https://pad.example.com", completedAddress("pad.example.com", cloudflare = true))
        assertEquals("https://example.com", completedAddress("https://example.com", cloudflare = true))
        assertEquals("https://example.com", completedAddress("example.com", cloudflare = false))
        assertEquals("", completedAddress("  ", cloudflare = true))

        assertEquals("phone" to "example.com", CloudflareSetup.hostname("https://phone.example.com"))
        assertEquals("phone" to "example.com.cn", CloudflareSetup.hostname("https://phone.example.com.cn"))
        assertEquals("phone.lab" to "example.com", CloudflareSetup.hostname("https://phone.lab.example.com"))
        assertEquals("" to "example.com.cn", CloudflareSetup.hostname("https://example.com.cn"))
    }

    @Test
    fun remoteRepliesParseSettingsAndErrorsAndGenerateSixDigitPin() {
        val (settings, error) = com.droidbridge.ui.product.mcp.RemoteReplies.parse(
            """{"schema_version":1,"configured":true,"enabled":true,"state":"running","public_origin":"https://phone.example.com","endpoint":"https://phone.example.com/mcp","tunnel_target":"http://127.0.0.1:8765","clients":[{"client_id":"c1","client_name":"Gemini","redirect_host":"gemini.google.com","authorized_ms":100,"last_used_ms":200}]}""",
        )
        assertEquals(null, error)
        assertEquals(true, settings?.configured)
        assertEquals("running", settings?.state)
        assertEquals("https://phone.example.com/mcp", settings?.endpoint)
        assertEquals("http://127.0.0.1:8765", settings?.tunnelTarget)
        assertEquals(1, settings?.clients?.size)
        assertEquals("Gemini", settings?.clients?.first()?.name)

        val (failedSettings, code) = com.droidbridge.ui.product.mcp.RemoteReplies.parse(
            """{"schema_version":1,"error":"INVALID_PIN"}""",
        )
        assertEquals(null, failedSettings)
        assertEquals("INVALID_PIN", code)

        val (tsSettings, tsErr) = com.droidbridge.ui.product.mcp.RemoteReplies.parse(
            """{"schema_version":1,"configured":true,"enabled":true,"transport":"tailscale_funnel","tsnet_available":true,"device_name":"pixel-9","auth_failure":{"code":"code_expired","at_ms":5},"state":"funnel_unavailable","enable_url":"https://login.tailscale.com/f/funnel?node=n123","tunnel_target":"http://127.0.0.1:8765","clients":[]}""",
        )
        assertEquals(null, tsErr)
        assertEquals("tailscale_funnel", tsSettings?.transport)
        assertEquals("funnel_unavailable", tsSettings?.state)
        assertEquals("pixel-9", tsSettings?.deviceName)
        assertEquals(com.droidbridge.ui.product.mcp.RemoteAuthFailure("code_expired", 5), tsSettings?.authFailure)
        assertEquals("pixel-9", com.droidbridge.ui.product.mcp.TailscaleSetup.deviceName(" Pixel－９ "))
        assertTrue(listOf("", "a", "pixel-9").all(com.droidbridge.ui.product.mcp.TailscaleSetup::isDeviceName))
        assertTrue(listOf("my phone", "手机", "-a", "a-", "a".repeat(64)).none(com.droidbridge.ui.product.mcp.TailscaleSetup::isDeviceName))
        assertEquals("https://login.tailscale.com/f/funnel?node=n123", tsSettings?.enableUrl)

        assertEquals(
            listOf(com.droidbridge.ui.product.mcp.RemoteLogLine(5, "Failed to get tunnel", error = true)),
            RemoteReplies.log("""{"schema_version":1,"lines":[{"at_ms":5,"text":"Failed to get tunnel","error":true}]}"""),
        )
        assertEquals(null, RemoteReplies.log("""{"schema_version":1,"error":"INVALID_REQUEST"}"""))
    }

    @Test
    fun whatWasReadBeforeThePauseChangedIsToldAsWhatItBecomes() {
        val mcp = """{"schema_version":1,"enabled":true,"listener":"paused","endpoint":"http://127.0.0.1:8765/mcp","protocol_version":"2026-07-28"}"""
        val paused = HomeUiState(mcp = McpSettingsReplies.settings(mcp), tunnel = TUNNEL_OFF, remote = REMOTE_OFF, paused = true)
        assertEquals(AgentConnections(Off, Off, Paused), paused.agentConnections())
        assertEquals(AgentConnections(Off, Off, Starting), paused.copy(paused = false).agentConnections())
        val running = paused.mcp?.copy(listener = McpListenerState.Running)
        assertEquals(AgentConnections(Off, Off, Paused), paused.copy(mcp = running).agentConnections())
        assertTrue(paused.pausable)
        // A run started by hand needs neither a connection nor an enabled Automation.
        assertEquals(listOf(false, true), listOf(0, 1).map { HomeUiState(feed = ActivityFeed(it, emptyList())).pausable })
        assertFalse(HomeUiState(tunnel = TUNNEL_OFF).pausable)
        assertEquals(true, pausedIn("""{"schema_version":1,"paused":true}"""))
        assertNull(pausedIn("""{"schema_version":1,"error":"IO_ERROR"}"""))
    }

    @Test
    fun homesTitleNeverSaysBetterThanItsRows() {
        fun ready(readiness: RuntimeReadiness) =
            ClientState.Available(RuntimeSnapshot(36, "root", 1, readiness, null, emptyMap(), emptyMap()))
        fun title(agents: AgentConnections, attention: Int = 0, checking: Boolean = false) =
            HomeProjection.status(ready(RuntimeReadiness.Ready), agents, attention, checking, paused = false)
        val inUse = AgentConnections(Off, InUse, Off)
        // One connection that needs the user counts whatever the others do.
        for (other in ConnectionUse.entries) {
            assertEquals(other.name, HomeStatus.NeedsAttention, title(AgentConnections(Blocked, other, other)))
        }
        for (agents in listOf(inUse, AgentConnections(Off, Off, Off), AgentConnections(Off, Waiting, Unread))) {
            assertEquals(HomeStatus.NeedsAttention, title(agents, attention = 1, checking = true))
            assertEquals(HomeStatus.Checking, title(agents, checking = true))
        }
        // Without a fault the connection that got furthest decides.
        assertEquals(HomeStatus.Usable, title(inUse))
        assertEquals(HomeStatus.Usable, title(AgentConnections(Unread, InUse, Starting)))
        assertEquals(HomeStatus.WaitingForAgent, title(AgentConnections(Starting, Off, Waiting)))
        assertEquals(HomeStatus.Connecting, title(AgentConnections(Unread, Starting, Off)))
        assertEquals(HomeStatus.Checking, title(AgentConnections(Unread, Off, Off)))
        assertEquals(HomeStatus.NoAgentConnected, title(AgentConnections(Off, Off, Off)))
        // Without a running Runtime nothing read earlier counts.
        fun without(client: ClientState) = HomeProjection.status(client, inUse, attention = 1, checking = true, paused = true)
        assertEquals(HomeStatus.Paused, without(ready(RuntimeReadiness.Ready)))
        assertEquals(HomeStatus.Starting, without(ClientState.Connecting))
        assertEquals(HomeStatus.Starting, without(ClientState.Disconnected))
        assertEquals(HomeStatus.Starting, without(ready(RuntimeReadiness.Initializing)))
        assertEquals(HomeStatus.Unavailable, without(ready(RuntimeReadiness.Unavailable)))
    }

    @Test
    fun I11_G07_diagnosticsExportCarriesPriorInstanceFaultsWithoutALiveRuntime() {
        val base = Files.createTempDirectory("droidbridge-i11-diag").toFile()
        try {
            val diagnostics = File(base, "diagnostics").apply { mkdirs() }
            File(diagnostics, "host.json").writeText(
                """{"schema_version":1,"records":[{"record_id":"99600000-0000-4000-8000-000000000001","at":"2026-09-14T08:00:00.000Z",""" +
                    """"component":"host_controller","code":"IO_ERROR","phase":"host_start","product_version":"0.1.0",""" +
                    """"boot_id":"99600000-0000-4000-8000-000000000002","runtime_instance_id":"99600000-0000-4000-8000-000000000003","repeat_count":2}]}""",
            )
            File(diagnostics, "runtime.json").writeText("""{"schema_version":1,"records":[{"record_id":"bad"}]}""")
            File(diagnostics, "maintenance.json").writeText("""{"schema_version":1,"records":[]}""")

            val files = DiagnosticsExport.readFaultFiles(base)
            assertEquals(FaultFileStatus.Ok, files.getValue("host").status)
            assertEquals(FaultFileStatus.Corrupt, files.getValue("runtime").status)
            assertEquals(FaultFileStatus.Missing, files.getValue("supervisor").status)
            assertEquals(FaultFileStatus.Ok, files.getValue("maintenance").status)

            val now = Instant.parse("2026-09-15T08:09:10.123456Z")
            for (live in listOf(null, """{"schema_version":1,"session":{"started":false,"start_failure":"IO_ERROR"}}""", "not json")) {
                val export = Json.parseToJsonElement(
                    DiagnosticsExport.build(now, buildJsonObject { put("apk_version_name", "0.1.0") }, live, files, buildJsonObject { put("application_id", "x") }),
                ).jsonObject
                assertEquals("unavailable", export.getValue("live_status").jsonPrimitive.content)
                assertFalse(export.containsKey("live_snapshot"))
                assertEquals("2026-09-15T08:09:10.123Z", export.getValue("generated_at").jsonPrimitive.content)
                val host = export.getValue("fault_files").jsonObject.getValue("host").jsonObject
                assertEquals("ok", host.getValue("status").jsonPrimitive.content)
                assertEquals("IO_ERROR", host.getValue("records").jsonArray.single().jsonObject.getValue("code").jsonPrimitive.content)
                assertFalse(export.getValue("fault_files").jsonObject.getValue("runtime").jsonObject.containsKey("records"))
            }
            val available = Json.parseToJsonElement(
                DiagnosticsExport.build(now, buildJsonObject { }, """{"schema_version":1,"session":{"started":true,"host":"apk_runtime"},"status":{"runtime":{}}}""", files, buildJsonObject { }),
            ).jsonObject
            assertEquals("available", available.getValue("live_status").jsonPrimitive.content)
            assertTrue(available.getValue("live_snapshot").jsonObject.containsKey("status"))
            assertEquals("droidbridge-diagnostics-20260915-080910.json", DiagnosticsExport.fileName(now))
        } finally {
            base.deleteRecursively()
        }
    }

    @Test
    fun I11_G05_licensesAndMaintenanceRepliesComeFromTheirOwners() {
        val inventory = File("../tools/third-party-direct.tsv").readText()
        val entries = ProductInfo.licenses(inventory)
        assertTrue(entries.isNotEmpty())
        assertTrue(entries.none { it.name.contains("WinFlexBison") })
        assertEquals(entries.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.name }), entries)
        assertEquals("1.10.6 | BSD-3-Clause", entries.single { it.name == "libpcap" }.supportingText)
        assertNull(ProductInfo.repositoryUrl("UNCONFIGURED", "droidbridge"))
        assertEquals("https://github.com/o/r", ProductInfo.repositoryUrl("o", "r"))

        val state = requireNotNull(MaintenanceReplies.state("""{"schema_version":1,"blocker":"store_corrupt","cleanup":"verified"}"""))
        assertEquals(MaintenanceBlocker.StoreCorrupt, state.blocker)
        assertTrue(state.recoveryRequired && state.resetAvailable)
        assertFalse(requireNotNull(MaintenanceReplies.state("""{"schema_version":1,"blocker":"owner_corrupt","cleanup":"unverified"}""")).resetAvailable)
        assertNull(MaintenanceReplies.state("""{"schema_version":1,"error":"IO_ERROR"}"""))
        assertTrue(MaintenanceReplies.resetSucceeded("""{"schema_version":1,"reset":true}"""))
        assertFalse(MaintenanceReplies.resetSucceeded("""{"schema_version":1,"error":"HOST_TRANSITION_PENDING"}"""))
    }

    @Test
    fun stopControlsAreReadWholeOrNotAtAll() {
        assertEquals(
            StopControls(button = false, volumeKeys = true),
            StopControls.of("""{"schema_version":1,"button":false,"volume_keys":true}"""),
        )
        assertNull(StopControls.of("""{"schema_version":1,"error":"IO_ERROR"}"""))
        assertNull(StopControls.of("""{"schema_version":1,"button":true}"""))
    }

    @Test
    fun a_choice_of_how_the_small_window_starts_is_there_for_the_next_process_that_asks() {
        val files = Files.createTempDirectory("droidbridge-second-screen").toFile()
        try {
            assertFalse(SecondScreenStart(files).collapsed)
            repeat(2) { assertTrue(SecondScreenStart(files).set(true)) }
            assertTrue(SecondScreenStart(files).collapsed)
            repeat(2) { assertTrue(SecondScreenStart(files).set(false)) }
            assertFalse(SecondScreenStart(files).collapsed)
            assertFalse(SecondScreenStart(File(files, "missing")).set(true))
        } finally {
            files.deleteRecursively()
        }
    }

    @Test
    fun activityEntriesKeepWhoDidWhatAndHowItEnded() {
        val reply = """{"schema_version":1,"entries":[
            {"at_epoch_ms":2,"agent":"Gemini","operation":"visual.interact","outcome":"completed"},
            {"at_epoch_ms":1,"agent":null,"operation":"command.run","outcome":"unknown","task_id":"t"}],"older":true}"""
        assertEquals(
            listOf(
                ActivityEntry(2, "Gemini", "visual", "interact", ActivityOutcome.Completed),
                ActivityEntry(1, null, "command", "run", ActivityOutcome.Unknown, "t"),
            ),
            ActivityReplies.log(reply)?.entries,
        )
        assertEquals(
            ActivityLog(emptyList(), clearedAtEpochMs = 7),
            ActivityReplies.log("""{"schema_version":1,"entries":[],"older":false,"cleared_at_epoch_ms":7}"""),
        )
        assertNull(ActivityReplies.log("""{"schema_version":1,"error":"IO_ERROR"}"""))
    }

    @Test
    fun oneCallIsReadWithItsCommandAndHowThatEnded() {
        val reply = """{"schema_version":1,"entry":{"at_epoch_ms":2,"agent":"Gemini","operation":"command.run",
            "subject":"ls\n/none","outcome":"failed","id":"i",
            "command":{"run_as":"root","exit_code":1,"timed_out":false,"duration_ms":1500}}}"""
        val entry = ActivityEntry(
            2, "Gemini", "command", "run", ActivityOutcome.Failed,
            id = "i", subject = "ls\n/none", command = CommandEnd("root", 1, false, 1_500),
        )
        assertEquals(EntryReading(entry, gone = false), ActivityReplies.entry(reply))
        assertEquals(EntryReading(null, gone = true), ActivityReplies.entry("""{"schema_version":1,"error":"NOT_FOUND"}"""))
        assertEquals(EntryReading(null, gone = false), ActivityReplies.entry("""{"schema_version":1,"error":"IO_ERROR"}"""))
    }

    private fun snapshot(state: String, cancelRequested: Boolean) = TaskSnapshot(
        taskId = "t", state = state, tool = "command", action = "run", createdAt = "2026-09-15T08:00:00.000Z",
        startedAt = null, endedAt = null, executionClass = null, cancelRequested = cancelRequested,
        result = JsonPrimitive("x").takeIf { false }, error = null,
    )

    private companion object {
        val TUNNEL_OFF = requireNotNull(
            TunnelSettingsReplies.settings(
                """{"schema_version":1,"configured":false,"enabled":false,"state":"stopped","protocol_version":"2026-07-28"}""",
            ),
        )
        val REMOTE_OFF = requireNotNull(
            RemoteReplies.parse("""{"schema_version":1,"configured":false,"enabled":false,"state":"off","clients":[]}""").first,
        )
    }
}
