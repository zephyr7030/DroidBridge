package com.droidbridge.standalone.runtimehost

internal object NativeRuntime {
    external fun nativeStart(canonicalBase: String, environmentJson: String): String
    external fun nativeSubmit(envelope: ByteArray): ByteArray
    external fun nativeQueryArtifacts(query: ByteArray, descriptor: IntArray): ByteArray?
    external fun nativeMcpStart(port: Int, token: String, productVersion: String): Boolean
    external fun nativeMcpSetToken(token: String): Boolean
    external fun nativeMcpStop(): Boolean
    external fun nativeMcpState(): String?
    external fun nativeMcpLastCall(): Long
    external fun nativeRemoteSettings(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
    ): String?
    external fun nativeRemoteConfigure(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        transport: String,
        publicUrl: String,
        deviceName: String,
    ): String?
    external fun nativeRemotePair(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
    ): String?
    external fun nativeRemoteSetEnabled(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        enabled: Boolean,
    ): String?
    external fun nativeRemoteRevoke(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        clientId: String,
    ): String?
    external fun nativeRemoteRename(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
        clientId: String,
        name: String,
    ): String?
    external fun nativeRemoteClear(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
    ): String?
    external fun nativeRemoteRestore(
        baseDir: String,
        port: Int,
        productVersion: String,
        tsnetBinary: String?,
    ): Boolean
    external fun nativeRemoteSuspend(): Boolean
    external fun nativeRemoteIsEnabled(baseDir: String): Boolean
    external fun nativeRemoteUpdateDns(serversCsv: String): Boolean
    external fun nativeTunnelStart(tunnelId: String, apiKey: String, productVersion: String): Boolean

    external fun nativeTunnelValidate(tunnelId: String, apiKey: String, productVersion: String): String?
    external fun nativeTunnelStop(): Boolean
    external fun nativeTunnelState(): String?
    external fun nativeTunnelLastCall(): Long
    external fun nativeTunnelLastError(): String?
    external fun nativeTunnelDiagnostics(): String?
    external fun nativeMaintenanceState(canonicalBase: String): String?
    external fun nativeResetRuntimeHostToApk(canonicalBase: String): String?
    external fun nativeResetRuntimeData(canonicalBase: String): String?
    external fun nativeStrandedExecutions(canonicalBase: String): Int
    external fun nativeClearStrandedExecutions(canonicalBase: String): String?
    external fun nativeCloseAdmissionForMaintenance(): String?
    external fun nativeReopenAdmission(canonicalBase: String): Boolean
    external fun nativeRegisterCapability(
        key: String,
        state: String,
        reason: String,
        sourceGeneration: Long,
        hasExecutor: Boolean,
    ): Boolean
    external fun nativeNetworkDefaultChanged(
        runtimeEpoch: String,
        hostGeneration: Long,
        runtimeInstanceId: String,
        subscriptionGeneration: Long,
        sourceGeneration: Long,
        networkId: String,
        transport: String,
    ): Boolean
    external fun nativeAutomationWake(): Boolean
    external fun nativeStopMainScreenAgent(): Boolean
    external fun nativeProbeAppGuard(guardPath: String): Boolean
    external fun nativePrepareShizukuGuardProof(executionId: String): Int
    external fun nativeSettleShizukuGuardProof(executionId: String): String
    external fun nativeAbortShizukuGuardProof(executionId: String): Boolean
    external fun nativeRecordHostFault(code: String, phase: String): Boolean
    external fun nativeRunAppCommand(executionId: String, requestJson: String): String?
    external fun nativeCancelAppCommand(executionId: String): Boolean
    external fun nativeRunI5DeviceBenchmark(benchmarkBase: String): String
}
