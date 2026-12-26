#!/system/bin/sh
# Installs the frontend App this module carries, unless exactly that APK is installed already,
# and lets it show the second screen's window and notification.
MODDIR=${0%/*}
APK="$MODDIR/frontend.apk"
[ -f "$APK" ] || exit 0
PACKAGE=$(cat "$MODDIR/frontend.package") || exit 1
INSTALLED=$(pm path "$PACKAGE" 2>/dev/null | sed -n '1s/^package://p')
if [ -z "$INSTALLED" ] || ! cmp -s "$INSTALLED" "$APK"; then
    # The package installer reads the APK from shell storage, which it can always reach.
    STAGED=/data/local/tmp/droidbridge-frontend.apk
    cp "$APK" "$STAGED" && chmod 0644 "$STAGED" && pm install -r "$STAGED"
    STATUS=$?
    rm -f "$STAGED"
    [ $STATUS -eq 0 ] || exit $STATUS
    # Android compiles an App only once the phone is idle and charging, and until then its pages drop
    # frames. The App has to store the profile it carries first: without one nothing is compiled.
    am broadcast --include-stopped-packages -a androidx.profileinstaller.action.INSTALL_PROFILE \
        "$PACKAGE/androidx.profileinstaller.ProfileInstallReceiver" >/dev/null 2>&1 &&
        cmd package compile -m speed-profile -f "$PACKAGE" >/dev/null 2>&1
fi
# Only while nobody has decided: a user who turned it off in Settings keeps it off. Without it the
# App says so and leads to the setting, so a failure here is no failed installation.
case "$(appops get "$PACKAGE" SYSTEM_ALERT_WINDOW)" in
    *allow*|*deny*|*ignore*) ;;
    *) appops set "$PACKAGE" SYSTEM_ALERT_WINDOW allow ;;
esac
case "$(dumpsys package "$PACKAGE" | grep 'POST_NOTIFICATIONS: granted=')" in
    *granted=true*|*USER_SET*|*USER_FIXED*) ;;
    *) pm grant "$PACKAGE" android.permission.POST_NOTIFICATIONS ;;
esac
exit 0
