#!/system/bin/sh
set -eu
stage=@STAGE@
hash=@HASH@
trust=@TRUST@
[ "$(id -u)" = 0 ] || { echo 'Root access required' >&2; exit 1; }
command -v nsenter >/dev/null || { echo 'Android nsenter is required' >&2; exit 1; }
[ -d "$trust" ] || { echo 'Android CA trust store not found' >&2; exit 1; }
lock=/data/local/tmp/f1-ca-install.lock
mkdir "$lock" || { echo 'Another CA install is active; check device before removing stale lock' >&2; exit 1; }
trap 'rmdir "$lock"' EXIT
# Backing files must survive cleanup: every bind mount uses this directory until reboot.
backing=$(mktemp -d /data/local/tmp/f1-ca-store.XXXXXXXX)
chmod 755 "$backing"
cp "$trust"/* "$backing/"
n=0
while [ -e "$backing/$hash.$n" ]; do
    if cmp -s "$stage/certificate.pem" "$backing/$hash.$n"; then break; fi
    n=$((n+1))
done
cp "$stage/certificate.pem" "$backing/$hash.$n"
chown -R 0:0 "$backing"
chmod 644 "$backing"/*
# Preserve the device policy's CA labels (newer Android uses a dedicated CA type).
dir_context=$(ls -Zd "$trust" | awk '{print $1}')
file_context=
for cert in "$trust"/*; do
    if [ -f "$cert" ]; then file_context=$(ls -Z "$cert" | awk '{print $1}'); break; fi
done
case "$dir_context" in u:object_r:*:s0*) :;; *) echo 'Cannot determine CA directory SELinux context' >&2; exit 1;; esac
case "$file_context" in u:object_r:*:s0*) :;; *) echo 'Cannot determine CA file SELinux context' >&2; exit 1;; esac
chcon "$dir_context" "$backing"
chcon "$file_context" "$backing"/*
mount --bind "$backing" "$trust"
cmp -s "$backing/$hash.$n" "$trust/$hash.$n"
# Update init/zygote and existing app namespaces. New applications inherit zygote's mount.
zygotes="$(pidof zygote zygote64 2>/dev/null || true)"
[ -n "$zygotes" ] || { echo 'No zygote found; overlay exists only in root namespace' >&2; exit 1; }
apps=$(ps -A -o PID,PPID | awk -v parents="$zygotes" 'NR>1 { n=split(parents,p," "); for(i=1;i<=n;i++) if($2==p[i]) print $1 }')
seen=" $(readlink /proc/$$/ns/mnt) "
failed=0
for pid in 1 $zygotes $apps; do
    [ -e "/proc/$pid/ns/mnt" ] || continue
    ns=$(readlink "/proc/$pid/ns/mnt") || continue
    case "$seen" in *" $ns "*) continue;; esac
    seen="$seen$ns "
    if nsenter -t "$pid" -m -- sh -c 'mount --bind "$1" "$2" && cmp -s "$1/$3" "$2/$3"' sh "$backing" "$trust" "$hash.$n"; then
        :
    elif [ -e "/proc/$pid/ns/mnt" ]; then
        failed=$((failed+1))
    fi
done
echo "F1_CERT|$trust/$hash.$n|$failed"
