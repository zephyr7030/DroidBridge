package android.app;

// Compile-only declaration; the device framework supplies this class at runtime.
public interface IActivityManager extends android.os.IInterface {
    int sendIntentSender(IApplicationThread caller, android.content.IIntentSender target, android.os.IBinder whitelistToken, int code, android.content.Intent intent, String resolvedType, android.content.IIntentReceiver finishedReceiver, String requiredPermission, android.os.Bundle options) throws android.os.RemoteException;

    public static abstract class Stub extends android.os.Binder implements IActivityManager {
        public static IActivityManager asInterface(android.os.IBinder binder) {
            throw new RuntimeException("Stub!");
        }
    }
}
