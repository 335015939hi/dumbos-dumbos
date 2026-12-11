#!/system/bin/sh

set -eu
set -o pipefail

# These should match dumbosd-wrapper.sh
tmpdir=/data/local/tmp/dumb
oldlogdir="$tmpdir/logs"
uploadinglogdir="$tmpdir/logs-uploading"
tarball="$tmpdir/uploading.tar.zst"

sleep 60

mkdir -p "$uploadinglogdir"

uploadinglogsubdir="$uploadinglogdir/$(date '+%Y%m%d-%H%M%S')"

mkdir -p "$uploadinglogsubdir"
# Move entries individually; keep oldlogdir itself intact.
for f in "$oldlogdir"/* "$oldlogdir"/.[!.]* "$oldlogdir"/..?*; do
  [[ -e "$f" || -L "$f" ]] || continue
  mv -- "$f" "$uploadinglogsubdir/"
done

# Include previous batches that failed to upload.
set -A batches -- "$uploadinglogdir"/*

# Nothing to upload.
if [[ ! -e ${batches[0]} && ! -L ${batches[0]} ]]; then
  exit 0
fi

if ! tar -c -- "$uploadinglogdir" | zstd-static -6 >"$tarball"; then
  exit 1
fi

if ! /system/bin/dumbos upload_data "$tarball"; then
  exit 1
fi

# Only discard pending logs after successful upload.
rm -rf -- "$uploadinglogdir"
rm -f "$tarball"
