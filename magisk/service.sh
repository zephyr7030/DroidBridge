#!/system/bin/sh
MODDIR=${0%/*}
[ ! -e "$MODDIR/disable" ] && [ ! -e "$MODDIR/remove" ] || exit 0
# A module installed where Android could not install packages leaves its frontend to the first
# boot that can.
(
    until [ "$(getprop sys.boot_completed)" = "1" ]; do sleep 2; done
    sh "$MODDIR/frontend.sh"
) >/dev/null 2>&1 &
# Hot replacement is proven by the old supervisor tracking its own child. Do not hand off
# to init during that transaction, even if an RC from the current boot is registered.
parent_exe=$(readlink "/proc/$PPID/exe" 2>/dev/null)
case "$parent_exe" in
    */droidbridge-supervisor|*/droidbridge-supervisor\ \(deleted\)) ;;
    *)
        if [ -f "$MODDIR/initrc/supervisor.rc" ] && [ -f "$MODDIR/root-environment.sh" ]; then
            . "$MODDIR/root-environment.sh"
            if start_init_supervisor "${MODDIR##*/}"; then
                exit 0
            fi
        fi
        ;;
esac
exec "$MODDIR/bin/droidbridge-supervisor" >/dev/null 2>&1
