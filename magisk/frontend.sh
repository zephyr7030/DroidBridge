#!/system/bin/sh
# Installs the frontend App this module carries, unless exactly that version is installed already,
# and lets it show the second screen's window and notification.
MODDIR=${0%/*}
APK="$MODDIR/frontend.apk"
[ -f "$APK" ] || exit 0
PACKAGE=$(cat "$MODDIR/frontend.package") || exit 1
WANTED=$(sed -n 's/^versionCode=//p' "$MODDIR/module.prop")
INSTALLED=$(pm list packages --show-versioncode "$PACKAGE" 2>/dev/null | sed -n "s/^package:$PACKAGE versionCode:\([0-9]*\)\$/\1/p")
if [ -z "$WANTED" ] || [ "$INSTALLED" != "$WANTED" ]; then
    # The package installer reads the APK from shell storage, which it can always reach.
    STAGED=/data/local/tmp/droidbridge-frontend.apk
    cp "$APK" "$STAGED" && chmod 0644 "$STAGED" && pm install -r "$STAGED"
    STATUS=$?
    rm -f "$STAGED"
    [ $STATUS -eq 0 ] || exit $STATUS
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
