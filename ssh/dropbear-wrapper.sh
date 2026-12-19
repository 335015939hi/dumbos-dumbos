#!/system/bin/sh

set -eu

tmpdir=/data/local/tmp/dumb
dropbeardir="$tmpdir"/dropbear
oldlogdir="$tmpdir"/logs
authkeysdir="/dev/dropbear"
hostkeyfile="$dropbeardir/id_dropbear"

logfile="$dropbeardir/dropbear-$(/system/bin/date '+%Y%m%d-%H%M%S').log"

/system/bin/mkdir -p -- "$dropbeardir"
/system/bin/mkdir -p -- "$tmpdir"
/system/bin/mkdir -p -- "$oldlogdir"
/system/bin/mkdir -p -- "$authkeysdir"

for path in "$dropbeardir"/*.log; do
  [ -e "$path" ] || [ -L "$path" ] || continue
  /system/bin/mv -- "$path" "$oldlogdir"/
done

exec >>"$logfile" 2>&1

chown 0:0 "$authkeysdir"
chmod 700 "$authkeysdir"
cp /etc/authorized_keys "$authkeysdir"/authorized_keys
chmod 600 "$authkeysdir"/authorized_keys

if ! [ -f "$hostkeyfile" ]; then
  dropbearkey -f "$hostkeyfile" -t ed25519
fi

# arguments:
# -r <> : path to host key file
# -e : pass environment to children
# -F : keep in foreground
# -l <> : bind to interface (loopback)
# -p <> : listen on port (3350, needs to match daemon/websocket/websocket.h)
# -D <> : directory containing authorized_keys file. this and its parents should be root owned and non group/other writable
exec dropbear -r "$hostkeyfile" -e -F -l lo -p 3350 -D "$authkeysdir"
