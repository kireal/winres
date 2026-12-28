# Separate from host sampling. Neither Docker nor its sockets are consulted
# unless the owner enables this host and opens its machine detail.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C
docker=
for binary in /usr/bin/docker /usr/local/bin/docker /opt/homebrew/bin/docker \
    /Applications/OrbStack.app/Contents/MacOS/xbin/docker \
    /Applications/Docker.app/Contents/Resources/bin/docker; do
    if [ -x "$binary" ] && [ -f "$binary" ]; then docker=$binary; break; fi
done
if [ -z "$docker" ]; then echo "MC1 cli"; exit 0; fi
# Ignore saved contexts, credentials, remote addresses and custom formats.
engine() {
    env -i PATH="$PATH" LC_ALL=C HOME=/var/empty "$docker" --config /var/empty \
        --host "unix://$socket" "$@" </dev/null 2>/dev/null
}
if [ "$(uname -s)" = Darwin ]; then
    set -- "$HOME/.orbstack/run/docker.sock" "$HOME/.docker/run/docker.sock" "$HOME/.colima/default/docker.sock"
else
    set -- "/run/user/$(id -u)/docker.sock"
fi
set -- "$@" /var/run/docker.sock
count=0
for s in "$@"; do
    if [ -S "$s" ]; then socket=$s; count=$((count+1)); fi
done
if [ "$count" -eq 0 ]; then echo "MC1 socket"; exit 0; fi
echo "MC1 ready"
while IFS= read -r request; do
    [ "$request" = c ] || exit 0
    # A stopped engine can leave a socket inode. With several candidates,
    # choose a responding one once, then use it for the entire open panel.
    if [ "$count" -gt 1 ]; then
        for socket in "$@"; do
            if [ -S "$socket" ] && engine version --format "{{.Server.Version}}" >/dev/null; then
                count=1
                break
            fi
        done
        if [ "$count" -ne 1 ]; then echo "MC1 failed"; exit 0; fi
    fi
    if engine stats --no-stream --format "{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}"; then
        echo "MC1 end"
    else
        echo "MC1 failed"
        exit 0
    fi
done
