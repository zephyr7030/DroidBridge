#!/system/bin/sh
# The installers can expose compatibility Magisk variables, so prefer their own identifiers.
detect_root_provider() {
    if [ "${APATCH:-false}" = true ]; then
        echo apatch
    elif [ "${KSU:-false}" = true ]; then
        echo kernelsu
    elif [ -n "${MAGISK_VER_CODE:-}" ] || [ -n "${MAGISK_VER:-}" ]; then
        echo magisk
    else
        echo unknown
    fi
}

# A userspace capability probe, not a guarantee that this boot image injects RCs:
# KernelSU can be late-loaded or patched with --no-custom-rc.
supports_initrc() {
    [ "$1" = kernelsu ] && [ "${KSU_RUNTIME_MODE:-}" != late-load ] &&
        [ -n "$2" ] && "$2" initrc --help >/dev/null 2>&1
}

init_service_name() {
    case "$1" in
        droidbridge|droidbridge_debug) printf '%s_supervisor\n' "$1" ;;
        *) return 1 ;;
    esac
}

write_initrc() {
    service_name=$(init_service_name "$2") || return 1
    mkdir -p "$1/initrc" || return 1
    cat > "$1/initrc/supervisor.rc" <<RC
service $service_name /data/adb/modules/$2/bin/droidbridge-supervisor
    user root
    group root
    disabled
    seclabel u:r:ksu:s0
    setenv DROIDBRIDGE_INIT_MANAGED 1
    setenv DROIDBRIDGE_UPDATE_AT_BOOT 1
    restart_period 5
RC
}

# Called only by the module's late_start service.sh, after the root manager has processed enabled
# modules. Do not add an unconditional boot trigger: stale RCs must not start a disabled module.
start_init_supervisor() {
    name=$(init_service_name "$1") || return 1
    case "$(getprop "init.svc.$name")" in
        running|restarting) return 0 ;;
    esac
    if ! setprop ctl.start "$name"; then
        case "$(getprop "init.svc.$name")" in
            running|restarting|stopping) return 0 ;;
            *) return 1 ;;
        esac
    fi
    # A successful ctl.start is not proof of a working service (e.g. the SELinux context may fail).
    count=0
    while [ "$count" -lt 5 ]; do
        if [ "$(getprop "init.svc.$name")" = running ]; then
            sleep 1
            [ "$(getprop "init.svc.$name")" = running ] && return 0
        fi
        sleep 1
        count=$((count + 1))
    done
    # Cancel the pending/restarting service before falling back to a shell-launched supervisor.
    if ! setprop ctl.stop "$name" >/dev/null 2>&1; then
        # The start was accepted, so do not race a possible delayed restart.
        return 0
    fi
    count=0
    while [ "$count" -lt 5 ]; do
        case "$(getprop "init.svc.$name")" in
            ''|stopped) return 1 ;;
        esac
        sleep 1
        count=$((count + 1))
    done
    # Never start a competing daemon if init still owns one.
    return 0
}
