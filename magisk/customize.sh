SKIPUNZIP=0

. "$MODPATH/root-environment.sh"
ROOT_PROVIDER=$(detect_root_provider)
printf '%s\n' "$ROOT_PROVIDER" > "$MODPATH/root-provider" || abort "! Cannot record the root provider"

# KernelSU collects module initrc/*.rc at installation time for the next boot.
# Magisk/APatch and old or late-loaded KernelSU keep the existing service.sh backend.
KSUD=/data/adb/ksud
if [ ! -x "$KSUD" ]; then
    KSUD=$(command -v ksud)
fi
if supports_initrc "$ROOT_PROVIDER" "$KSUD" && write_initrc "$MODPATH" "$(basename "$MODPATH")"; then
    set_perm_recursive "$MODPATH/initrc" 0 0 0755 0644
    ui_print "- Android init supervision available after reboot (with service.sh fallback)"
else
    rm -rf "$MODPATH/initrc"
    ui_print "- Using the existing DroidBridge supervisor"
fi

set_perm "$MODPATH/service.sh" 0 0 0755
set_perm "$MODPATH/root-environment.sh" 0 0 0644
set_perm "$MODPATH/frontend.sh" 0 0 0755
set_perm "$MODPATH/uninstall.sh" 0 0 0755
set_perm "$MODPATH/root-provider" 0 0 0644
set_perm "$MODPATH/bin/droidbridge-supervisor" 0 0 0755
set_perm "$MODPATH/bin/droidbridged" 0 0 0755
set_perm "$MODPATH/bin/droidbridge-exec-guard" 0 0 0755
set_perm "$MODPATH/bin/droidbridge-tsnet" 0 0 0755
set_perm "$MODPATH/bin/cloudflared" 0 0 0755
set_perm_recursive "$MODPATH/framework" 0 0 0755 0644

# The module and its frontend are one product: the frontend is installed with the module, or at the
# first boot that can install packages when this installer cannot.
if [ -f "$MODPATH/frontend.apk" ]; then
    ui_print "- Installing the DroidBridge Root app"
    if [ "$BOOTMODE" = "true" ] && sh "$MODPATH/frontend.sh"; then
        ui_print "- The app is installed, and may show its window over other apps unless you turned that off"
    else
        ui_print "- The app will be installed after the next boot"
    fi
fi

# A running DroidBridge from 0.8.5 (8005) on replaces itself once this installer is done; an older one
# turns itself off until the restart. The live module.prop is still the old version's here.
if [ "$BOOTMODE" = "true" ] && pidof droidbridge-supervisor >/dev/null; then
    running=$(sed -n 's/^versionCode=//p' "/data/adb/modules/$(basename "$MODPATH")/module.prop")
    name=$(init_service_name "$(basename "$MODPATH")")
    if [ "$(getprop "init.svc.$name")" = running ] || [ "$(getprop "init.svc.$name")" = restarting ]; then
        ui_print "- Restart the phone to update the init-managed DroidBridge"
    elif [ "${running:-0}" -ge 8005 ]; then
        ui_print "- DroidBridge changes to this version by itself. Restart only if the app asks for it"
    else
        ui_print "- Restart the phone to finish the update"
    fi
fi
