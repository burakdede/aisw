#!/usr/bin/env bash
set -euo pipefail

probe_uid=$1
probe_gid=$2
shift 2
[[ "$probe_uid" =~ ^[0-9]+$ && "$probe_gid" =~ ^[0-9]+$ ]]
if [ "${1:-}" = '--fixture-loopback' ]; then
	shift
	/usr/sbin/ip link set lo up
fi
mount --make-rprivate /
mount -t tmpfs -o size=1m,mode=755 tmpfs /home
mount -t tmpfs -o size=1m,mode=700 tmpfs /root
exec /usr/bin/setpriv --reuid "$probe_uid" --regid "$probe_gid" --init-groups -- "$@"
