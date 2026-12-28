export PATH=/usr/bin:/bin LC_ALL=C
grep -qi microsoft /proc/sys/kernel/osrelease || exit 71
cd /mnt/c/Windows/System32 || exit 71
[ -x ./WindowsPowerShell/v1.0/powershell.exe ] || exit 71
exec ./WindowsPowerShell/v1.0/powershell.exe -NoLogo -NoProfile -NonInteractive -Command "$1"
