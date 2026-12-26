# Installs $1: an APK, or an archive with the parts of one app (.xapk, .apks, .apkm). The files reach
# Android's installer through a pipe, since the system may open neither a file in shared storage nor
# one passed on to it. Exits with 44 when there is no file, 45 when it cannot be read and 47 when the
# app is installed without its data files.
# Android's own tools, whatever else is in the way of the caller.
PATH=/system/bin
[ -f "$1" ] || exit 44
[ -r "$1" ] || exit 45
listed=$(unzip -lq "$1" 2>/dev/null)

# Prints "size name" for each entry whose name matches $1 and does not match $2.
entries() {
    printf '%s\n' "$listed" | while read -r size date time name; do
        case $name in $2) continue ;; $1) echo "$size $name" ;; esac
    done
}
# unzip takes names as patterns.
content() { unzip -p "$archive" "$(printf '%s' "$1" | sed 's/[][*?\\]/\\&/g')"; }

archive=$1
parts=$(entries '*.apk' '')
if [ -n "$(entries AndroidManifest.xml '')" ] || [ -z "$parts" ]; then
    cat "$1" | cmd package install -r --user 0 -S "$(stat -L -c %s "$1")"
    exit
fi
# bundletool also packs whole APKs for old phones, and further variants of the same parts.
universal=$(entries universal.apk '')
split=$(entries 'splits/*.apk' '*_[1-9].apk')
parts=${universal:-${split:-$parts}}

created=$(cmd package install-create -r --user 0) || { echo "$created"; exit 1; }
session=${created##*[}
session=${session%]*}
trap '[ -z "$session" ] || cmd package install-abandon "$session" >/dev/null 2>&1' EXIT
printf '%s\n' "$parts" | {
    number=0
    while read -r size name; do
        number=$((number + 1))
        written=$(content "$name" | cmd package install-write -S "$size" "$session" "$number.apk" - 2>&1) ||
            { echo "$written"; exit 1; }
    done
} || exit 1
cmd package install-commit "$session" || exit 1
session=

entries 'Android/obb/*/*' '*/' | while read -r size name; do
    file=${name#Android/obb/}
    case $file in */*/* | ../* | */..) continue ;; esac
    folder=/storage/emulated/0/Android/obb/${file%/*}
    # What an earlier version left there stays whole until the new file is.
    new=$folder/${file#*/}
    mkdir -p "$folder" && content "$name" >"$new.part" && mv -f "$new.part" "$new" ||
        { rm -f "$new.part"; exit 47; }
done
