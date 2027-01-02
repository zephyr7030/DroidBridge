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
