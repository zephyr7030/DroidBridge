package com.droidbridge.ui

import com.droidbridge.ui.product.automation.AutomationPlan
import com.droidbridge.ui.product.automation.AutomationPlans
import com.droidbridge.ui.product.automation.AutomationSteps
import com.droidbridge.ui.product.automation.ElementBy
import com.droidbridge.ui.product.automation.PlanKey
import com.droidbridge.ui.product.automation.PlanRunAs
import com.droidbridge.ui.product.automation.PlanStep
import com.droidbridge.ui.product.automation.PlanTrigger
import com.droidbridge.ui.product.automation.StepLine
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class I9_AutomationPlanTest {
    private val zone = ZoneId.of("Asia/Shanghai")
    private val today = LocalDate.of(2026, 9, 22)

    private fun saved(plan: AutomationPlan): JsonObject = JsonObject(
        AutomationPlans.encode(plan, zone, today) + ("automation_id" to JsonPrimitive("id")),
    )

    @Test
    fun everyTemplateStepAndTriggerSurvivesASaveAndReload() {
        val steps = listOf(
            PlanStep.OpenApp("com.example.app"),
            PlanStep.TapElement(ElementBy.Text, "签到", waitSeconds = 20, continueOnFailure = true),
            PlanStep.TapElement(ElementBy.ResourceId, "confirm", longPress = true),
            PlanStep.TypeText("hello"),
            PlanStep.TypeText("hello", target = "搜索", waitSeconds = 5),
            PlanStep.PressKey(PlanKey.Back),
            PlanStep.Wait(3),
            PlanStep.RunCommand("echo hi", PlanRunAs.Root, continueOnFailure = true),
            PlanStep.CopyText("copied"),
        )
        val triggers = listOf(
            PlanTrigger.Daily(LocalTime.of(8, 30)),
            PlanTrigger.Weekly(setOf(DayOfWeek.MONDAY, DayOfWeek.FRIDAY), LocalTime.of(21, 5)),
            PlanTrigger.Every(90),
            PlanTrigger.Once(today.plusDays(1).atTime(7, 0)),
            PlanTrigger.RuntimeStarted,
            PlanTrigger.NetworkChanged(null),
            PlanTrigger.NetworkChanged("wifi"),
            PlanTrigger.NotificationPosted("com.example.app"),
            PlanTrigger.NotificationPosted("com.example.app", title = "银行", text = "验证码"),
        )
        triggers.forEach { trigger ->
            val plan = AutomationPlan("morning", true, trigger, steps)
            val decoded = AutomationPlans.decode(saved(plan), zone)
            when (trigger) {
                // A one-off time is stored as an instant and read back in the device zone.
                is PlanTrigger.Once -> assertEquals(plan.copy(trigger = decoded!!.trigger), decoded)
                // A new schedule starts on the day it is saved and keeps that date from then on.
                is PlanTrigger.Daily -> assertEquals(plan.copy(trigger = trigger.copy(start = today)), decoded)
                is PlanTrigger.Weekly -> assertEquals(plan.copy(trigger = trigger.copy(start = today)), decoded)
                else -> assertEquals(plan, decoded)
            }
        }
    }

    @Test
    fun editingASavedScheduleKeepsItsStartDateAndAnotherZoneIsNotEdited() {
        val stored = JsonObject(
            saved(AutomationPlan("later", true, PlanTrigger.Daily(LocalTime.of(8, 0)), emptyList())) +
                ("trigger" to Json.parseToJsonElement(
                    """{"type":"rrule","rrule":"DTSTART:20261201T080000\nRRULE:FREQ=DAILY","timezone":"Asia/Shanghai"}""",
                )),
        )
        val plan = AutomationPlans.decode(stored, zone)!!
        val renamed = AutomationPlans.encode(plan.copy(name = "renamed"), zone, today)
        assertEquals(stored.getValue("trigger"), renamed.getValue("trigger"))

        val elsewhere = JsonObject(
            stored + ("trigger" to Json.parseToJsonElement(
                """{"type":"rrule","rrule":"DTSTART:20261201T080000\nRRULE:FREQ=DAILY","timezone":"America/New_York"}""",
            )),
        )
        assertEquals(null, AutomationPlans.decode(elsewhere, zone))
    }

    @Test
    fun templatesSaveTheShapesTheRuntimeValidates() {
        val plan = AutomationPlan(
            "weekly",
            true,
            PlanTrigger.Weekly(setOf(DayOfWeek.WEDNESDAY, DayOfWeek.MONDAY), LocalTime.of(8, 0)),
            listOf(PlanStep.TapElement(ElementBy.TextContains, "打卡", continueOnFailure = true)),
        )
        val encoded = AutomationPlans.encode(plan, zone, today)
        val trigger = encoded.getValue("trigger").jsonObject
        assertEquals("DTSTART:20260922T080000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE", trigger.getValue("rrule").jsonPrimitive.content)
        assertEquals("Asia/Shanghai", trigger.getValue("timezone").jsonPrimitive.content)
        val step = encoded.getValue("action").jsonObject.getValue("children").jsonArray.single().jsonObject
        assertEquals(
            Json.parseToJsonElement(
                """{"type":"call","tool":"visual","action":"element",
                   "args":{"operation":"tap","by":"text_contains","value":"打卡","wait_ms":10000},
                   "on_failure":"continue"}""",
            ),
            step,
        )
    }

    @Test
    fun whatNoTemplateRepresentsIsReadOnlyButStillDescribed() {
        val action = Json.parseToJsonElement(
            """{"type":"sequence","children":[
                 {"type":"call","tool":"visual","action":"element",
                  "args":{"operation":"tap","by":"text","value":"签到","wait_ms":10000},"on_failure":"continue"},
                 {"type":"conditional",
                  "condition":{"source":"result","key":"succeeded","operator":"equals","value":false},
                  "then":{"type":"call","tool":"command","action":"run",
                          "args":{"command":"echo retry","run_as":"shell","timeout_ms":5000,
                                  "max_output_bytes":65536,"as_task":false}}}]}""",
        ).jsonObject
        val automation = buildJsonObject {
            put("name", "advanced")
            put("enabled", true)
            put("trigger", buildJsonObject { put("type", "interval"); put("every_ms", 60_000) })
            put("action", action)
        }
        assertNull(AutomationPlans.decode(automation))
        assertEquals(
            listOf(StepLine.Repeat(0, 3, 250), StepLine.Delay(1, 1_500)),
            AutomationSteps.describe(
                Json.parseToJsonElement(
                    """{"type":"repeat","count":3,"delay_ms":250,"action":{"type":"delay","duration_ms":1500}}""",
                ).jsonObject,
            ),
        )
        assertEquals(
            listOf(
                StepLine.Step(0, PlanStep.TapElement(ElementBy.Text, "签到", continueOnFailure = true)),
                StepLine.If(0, "result", "succeeded", "equals", "false"),
                // A non-default timeout is not a template command, so it is named by its tool.
                StepLine.Call(
                    1,
                    "command",
                    "run",
                    buildJsonObject {
                        put("command", "echo retry")
                        put("run_as", "shell")
                        put("timeout_ms", 5_000)
                        put("max_output_bytes", 65_536)
                        put("as_task", false)
                    },
                ),
            ),
            AutomationSteps.describe(action),
        )
        assertNull(
            AutomationPlans.decodeTrigger(
                buildJsonObject {
                    put("type", "rrule")
                    put("rrule", "DTSTART:20260922T080000\nRRULE:FREQ=MONTHLY")
                    put("timezone", "Asia/Shanghai")
                },
            ),
        )
    }

    @Test
    fun a_web_address_a_message_and_a_manual_trigger_come_back_as_they_were_saved() {
        val zone = java.time.ZoneId.of("Asia/Shanghai")
        fun roundTrip(steps: List<PlanStep>) = AutomationPlans.decode(
            AutomationPlans.encode(
                AutomationPlan("name", true, PlanTrigger.Manual, steps), zone, java.time.LocalDate.of(2026, 9, 22),
            ),
            zone,
        )
        val steps = listOf(PlanStep.OpenUrl("https://example.com/a?b=c"), PlanStep.Notify("完成", "下载好了", true))
        assertEquals(AutomationPlan("name", true, PlanTrigger.Manual, steps), roundTrip(steps))
        fun address(typed: String) = (roundTrip(listOf(PlanStep.OpenUrl(typed)))!!.steps.single() as PlanStep.OpenUrl).url
        assertEquals("https://example.com", address("example.com"))
        assertEquals("https://localhost:8080/x", address(" localhost:8080/x"))
        assertEquals("tel:10086", address("tel:10086"))

        val stored = AutomationPlans.encode(
            AutomationPlan("name", true, PlanTrigger.Manual, listOf(PlanStep.OpenUrl("tel:1"))),
            zone, java.time.LocalDate.of(2026, 9, 22),
        ).toString()
        // The editor would turn this one into a web address.
        val other = Json.parseToJsonElement(stored.replace("tel:1", "custom:order/42")).jsonObject
        assertEquals(null, AutomationPlans.decode(other, zone))
    }
}
