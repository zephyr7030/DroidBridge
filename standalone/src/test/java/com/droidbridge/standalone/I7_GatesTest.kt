package com.droidbridge.standalone

import com.droidbridge.standalone.execution.android.AndroidExecutionBridge
import com.droidbridge.standalone.execution.android.AndroidExecutionRegistry
import com.droidbridge.standalone.execution.android.AndroidExecutionResult
import com.droidbridge.standalone.execution.android.CapabilityRegistration
import com.droidbridge.standalone.execution.android.RegisteredCapabilityState
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class I7_GatesTest {
    @Test
    fun i7_g10_executionResolvesItsExecutorByKeyAndGeneration() {
        val framework = AndroidExecutionBridge { AndroidExecutionResult(byteArrayOf()) }
        val replacement = AndroidExecutionBridge { AndroidExecutionResult(byteArrayOf()) }
        val registry = AndroidExecutionRegistry { _, _, _, _, _ -> true }
        assertTrue(
            registry.register(
                CapabilityRegistration(
                    key = "android.framework",
                    state = RegisteredCapabilityState.Available,
                    reason = null,
                    sourceGeneration = 7,
                    executor = framework,
                ),
            ),
        )
        assertSame(framework, registry.executor("android.framework", 7))
        assertNull(registry.executor("android.framework", 6))

        assertTrue(
            registry.register(
                CapabilityRegistration(
                    key = "android.framework",
                    state = RegisteredCapabilityState.Available,
                    reason = null,
                    sourceGeneration = 8,
                    executor = replacement,
                ),
            ),
        )
        assertSame(replacement, registry.executor("android.framework", 8))
        assertNull(registry.executor("android.framework", 7))
        assertTrue(
            runCatching {
                registry.register(
                    CapabilityRegistration(
                        key = "android.framework",
                        state = RegisteredCapabilityState.Unavailable,
                        reason = "BINDER_UNAVAILABLE",
                        sourceGeneration = 9,
                        executor = replacement,
                    ),
                )
            }.isFailure,
        )
    }
}
