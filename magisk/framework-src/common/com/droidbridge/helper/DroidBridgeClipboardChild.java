package com.droidbridge.helper;

import android.content.ClipData;
import android.content.pm.IPackageManager;
import android.content.pm.PackageManager;
import android.os.IBinder;
import android.os.PersistableBundle;
import android.os.RemoteException;
import android.os.ServiceManager;
import android.system.Os;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The short-lived S-MAGISK-005 clipboard child. The native launcher has already set
 * UID/GID 2000; this process proves that identity and calls the clipboard service as
 * `com.android.shell` for exactly one operation, or for one text that the clipboard holds until
 * the native launcher closes the input.
 */
public final class DroidBridgeClipboardChild {
    /** Tells our clipboard accesses from those of other shell processes in Android's records. */
    static final String ATTRIBUTION_TAG = "DroidBridge";
    private static final String SHELL_PACKAGE = "com.android.shell";
    private static final int SHELL_UID = 2_000;
    private static final int MAX_INPUT_BYTES = 262_144;
    private static final int MAX_TEXT_BYTES = 65_536;
    private static final int TEXT_LEFT_EXIT = 1;
    private static final String EXTRA_HOLD = "com.droidbridge.hold";

    private DroidBridgeClipboardChild() {}

    public static void main(String[] arguments) {
        JSONObject response;
        try {
            response = arguments.length == 1 && arguments[0].equals("hold") ? hold() : run(arguments);
        } catch (HelperException error) {
            response = failure(error.code);
        } catch (SecurityException error) {
            response = failure("PERMISSION_DENIED");
        } catch (JSONException | IllegalArgumentException | IOException error) {
            response = failure("INVALID_ARGUMENT");
        } catch (RemoteException error) {
            response = failure("CAPABILITY_UNAVAILABLE");
        } catch (Exception error) {
            response = failure("IO_ERROR");
        }
        answer(response);
    }

    private static void answer(JSONObject response) {
        PrintStream output = System.out;
        output.println(response);
        output.flush();
    }

    private static JSONObject run(String[] arguments) throws Exception {
        if (arguments.length != 1) throw new HelperException("INVALID_ARGUMENT");
        JSONObject input = new JSONObject(readInput(System.in));
        IBinder clipboard = clipboard();
        switch (arguments[0]) {
            case "probe":
                requireEmpty(input);
                return success(new JSONObject());
            case "read": {
                requireEmpty(input);
                ClipData clip = ApiBinding.readClip(clipboard);
                JSONObject result = new JSONObject();
                if (clip != null && clip.getItemCount() > 0 && clip.getItemAt(0).getText() != null) {
                    result.put("text", clip.getItemAt(0).getText().toString());
                }
                return success(result);
            }
            case "write":
                if (input.length() != 1) throw new HelperException("INVALID_ARGUMENT");
                ApiBinding.writeClip(clipboard, textClip(input));
                return completed();
            case "clear":
                requireEmpty(input);
                ApiBinding.clearClip(clipboard);
                return completed();
            default:
                throw new HelperException("INVALID_ARGUMENT");
        }
    }

    /**
     * Puts one text on the clipboard, answers, and takes it back once the input ends, also when the
     * launcher died. What was there before stays in this process whole, whatever kind it is.
     */
    private static JSONObject hold() throws Exception {
        JSONObject input = new JSONObject(readLine(System.in));
        if (input.length() != 1) throw new HelperException("INVALID_ARGUMENT");
        ClipData held = textClip(input);
        IBinder clipboard = clipboard();
        ClipData previous = ApiBinding.readClip(clipboard);
        String id = UUID.randomUUID().toString();
        PersistableBundle extras = new PersistableBundle();
        // ClipDescription.EXTRA_IS_SENSITIVE: keyboards keep the clip out of previews and history.
        extras.putBoolean("android.content.extra.IS_SENSITIVE", true);
        extras.putString(EXTRA_HOLD, id);
        held.getDescription().setExtras(extras);
        try {
            ApiBinding.writeClip(clipboard, held);
            answer(completed());
            while (System.in.read() != -1) {}
        } finally {
            try {
                takeBack(clipboard, id, previous);
            } catch (Exception left) {
                System.exit(TEXT_LEFT_EXIT);
            }
        }
        return completed();
    }

    private static void takeBack(IBinder clipboard, String id, ClipData previous) throws RemoteException {
        ClipData current = ApiBinding.readClip(clipboard);
        PersistableBundle extras = current == null ? null : current.getDescription().getExtras();
        // Something copied since then is the user's.
        if (extras == null || !id.equals(extras.getString(EXTRA_HOLD))) return;
        if (previous != null) {
            try {
                ApiBinding.writeClip(clipboard, previous);
                return;
            } catch (RuntimeException refused) {
                // Android lets only the app that owns a file put it on the clipboard.
            }
        }
        ApiBinding.clearClip(clipboard);
    }

    private static ClipData textClip(JSONObject input) throws HelperException, JSONException {
        String text = input.getString("text");
        if (text.getBytes(StandardCharsets.UTF_8).length > MAX_TEXT_BYTES) {
            throw new HelperException("INVALID_ARGUMENT");
        }
        return ClipData.newPlainText("", text);
    }

    private static IBinder clipboard() throws Exception {
        if (Os.getuid() != SHELL_UID || Os.getgid() != SHELL_UID) {
            throw new HelperException("PERMISSION_DENIED");
        }
        IPackageManager packages = IPackageManager.Stub.asInterface(ServiceManager.getService("package"));
        if (packages == null
            || packages.getPackageUid(SHELL_PACKAGE, 0L, 0) != SHELL_UID
            || packages.checkPermission(
                "android.permission.READ_CLIPBOARD_IN_BACKGROUND", SHELL_PACKAGE, 0)
                != PackageManager.PERMISSION_GRANTED) {
            throw new HelperException("PERMISSION_DENIED");
        }
        IBinder clipboard = ServiceManager.getService("clipboard");
        if (clipboard == null) throw new HelperException("CAPABILITY_UNAVAILABLE");
        return clipboard;
    }

    /** One line, which JSON is; the input stays open after it. */
    private static String readLine(InputStream input) throws IOException, HelperException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        int read;
        while ((read = input.read()) != '\n') {
            if (read == -1 || bytes.size() == MAX_INPUT_BYTES) throw new HelperException("INVALID_ARGUMENT");
            bytes.write(read);
        }
        return new String(bytes.toByteArray(), StandardCharsets.UTF_8);
    }

    private static String readInput(InputStream input) throws IOException, HelperException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] buffer = new byte[8_192];
        int read;
        while ((read = input.read(buffer)) != -1) {
            if (bytes.size() + read > MAX_INPUT_BYTES) throw new HelperException("INVALID_ARGUMENT");
            bytes.write(buffer, 0, read);
        }
        return new String(bytes.toByteArray(), StandardCharsets.UTF_8);
    }

    private static void requireEmpty(JSONObject input) throws HelperException {
        if (input.length() != 0) throw new HelperException("INVALID_ARGUMENT");
    }

    private static JSONObject completed() throws JSONException {
        return success(new JSONObject().put("completed", true));
    }

    private static JSONObject success(JSONObject result) throws JSONException {
        return new JSONObject().put("ok", true).put("result", result);
    }

    private static JSONObject failure(String code) {
        try {
            return new JSONObject().put("ok", false).put("code", code);
        } catch (JSONException impossible) {
            throw new IllegalStateException(impossible);
        }
    }
}
