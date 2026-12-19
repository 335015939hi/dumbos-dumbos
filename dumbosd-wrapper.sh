#!/system/bin/sh

set -eu

# these should match dumbos-log-upload.sh
tmpdir=/data/local/tmp/dumb
logdir="$tmpdir"/log
oldlogdir="$tmpdir"/logs

logfile="$logdir/dumbosd-$(/system/bin/date '+%Y%m%d-%H%M%S').log"

/system/bin/mkdir -p -- "$logdir"
/system/bin/mkdir -p -- "$tmpdir"
/system/bin/mkdir -p -- "$oldlogdir"

for path in "$logdir"/*; do
  [ -e "$path" ] || [ -L "$path" ] || continue
  /system/bin/mv -- "$path" "$oldlogdir"/
done

# TODO: find better solution
# give time for boot to complete so /dev/dumbos-userdata exists
sleep 7

exec >>"$logfile" 2>&1

/system/bin/date

echo '========DUMBOSD starting========'

exec /system/bin/dumbosd --tmpdir="$tmpdir"
