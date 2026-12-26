package com.droidbridge.standalone.execution.android

enum class RegisteredCapabilityState(val wireValue: String) {
    Available("available"),
    Unavailable("unavailable"),
    Unknown("unknown"),
}

data class CapabilityRegistration(
    val key: String,
    val state: RegisteredCapabilityState,
    val reason: String?,
    val sourceGeneration: Long,
    val executor: AndroidExecutionBridge? = null,
)

internal class AndroidExecutionRegistry(
    private val registrationSink: (
        key: String,
        state: String,
        reason: String,
        generation: Long,
        hasExecutor: Boolean,
    ) -> Boolean,
) {
    private data class Entry(
        val generation: Long,
        val executor: AndroidExecutionBridge?,
    )

    private val entries = mutableMapOf<String, Entry>()

    @Synchronized
    fun register(registration: CapabilityRegistration): Boolean {
        require(registration.sourceGeneration > 0)
        require(registration.state == RegisteredCapabilityState.Available || registration.executor == null)
        val current = entries[registration.key]
        if (current != null && registration.sourceGeneration < current.generation) return false
        val accepted = registrationSink(
            registration.key,
            registration.state.wireValue,
            registration.reason.orEmpty(),
            registration.sourceGeneration,
            registration.executor != null,
        )
        if (accepted) entries[registration.key] = Entry(registration.sourceGeneration, registration.executor)
        return accepted
    }

    @Synchronized
    fun executor(key: String, generation: Long): AndroidExecutionBridge? {
        val entry = entries[key] ?: return null
        return entry.executor.takeIf { entry.generation == generation }
    }

    /**
     * The executor currently registered under [key], whatever generation it holds. The App
     * surface's own executions carry its generation; their fence still settles staleness.
     */
    @Synchronized
    fun executor(key: String): AndroidExecutionBridge? = entries[key]?.executor
}
