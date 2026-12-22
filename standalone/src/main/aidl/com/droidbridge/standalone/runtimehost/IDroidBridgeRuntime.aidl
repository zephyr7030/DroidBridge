package com.droidbridge.standalone.runtimehost;

import com.droidbridge.standalone.runtimehost.IRuntimeCallback;
import com.droidbridge.standalone.runtimehost.IRuntimeEventCallback;

interface IDroidBridgeRuntime {
    void submit(in byte[] envelope, IRuntimeCallback callback);
    void cancelRequest(String requestId);
    void subscribe(IRuntimeEventCallback callback);
    void unsubscribe(IRuntimeEventCallback callback);
    void requestCapabilityRecheck();
    boolean requestShizukuAuthorization();
    String connections(String operation, String payload);
    String getMaintenanceState();
    String getDiagnosticsSnapshot();
    String resetRuntimeData();
    String getUpdateMaintenance();
    String beginProductUpdate(in byte[] manifest, in byte[] signature);
    String installUpdateApk(String updateId);
    String cancelUpdate(String updateId);
    int getStrandedExecutions();
    String clearStrandedExecutions();
    boolean getKeepAliveEnabled();
    boolean getKeepAliveInEffect();
    boolean setKeepAliveEnabled(boolean enabled);
}
