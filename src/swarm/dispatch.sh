# The destination is a separate argument to the local OpenSSH client.
# All three script arguments are constant for a given build.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin:/run/current-system/profile/bin LC_ALL=C
case "$(uname -s)" in
    Darwin)
        version=$(/usr/bin/sw_vers -productVersion) || exit 71
        [ "${version%%.*}" -ge 13 ] || exit 71
        umask 077
        dir=$(mktemp -d "${TMPDIR:-/tmp}/macres.XXXXXXXX") || exit 72
        bin="$dir/MacResSampler"
        cleanup() { rm -f "$bin"; rmdir "$dir"; }
        trap cleanup EXIT
        trap "exit 1" HUP INT TERM
        printf %s "$2" | /usr/bin/base64 -D | /usr/bin/gzip -dc > "$bin" || exit 72
        digest=$(/usr/bin/shasum -a 256 "$bin") || exit 72
        [ "${digest%% *}" = "$1" ] || exit 72
        chmod 700 "$bin" && /usr/bin/codesign --verify --strict "$bin" || exit 72
        "$bin" || exit 72 ;;
    Linux)
        for cmd in awk timeout dd; do
            command -v "$cmd" >/dev/null 2>&1 || exit 71
        done
        [ -r /proc/stat ] && [ -r /proc/meminfo ] && [ -r /proc/uptime ] || exit 71
        exec awk -v mr_arch="$(uname -m)" "$3" ;;
    *) exit 71 ;;
esac
