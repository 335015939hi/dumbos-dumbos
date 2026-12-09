#!/system/bin/sh

set -eu

# this should match dumbosd-wrapper.sh
oldlogdir="/data/local/tmp/dumb/logs"

dir="/data/local/tmp/dumb/singbox"
configdir="$dir/config"
logfile="$dir/singbox.log"

mkdir -p "$dir"
mkdir -p "$configdir"
mkdir -p "$oldlogdir"

if [[ -f "$logfile" ]]; then
  newlogfile="$oldlogdir/sing-box-$(date '+%Y%m%d-%H%M%S').log"
  mv "$logfile" "$newlogfile"
  gzip -9 "$newlogfile"
fi

exec 1>"$logfile" 2>&1

cat <<'EOF' >"$configdir/0000-base.json"
{
  "$schema": "https://sing-box.sagernet.org/schema.json",

  "log": {
    "level": "debug",
    "timestamp": true
  },

  "dns": {
    "servers": [
      {
        "type": "udp",
        "tag": "dns-upstream",
        "server": "8.8.8.8"
      }
    ],
    "final": "dns-upstream",
    "reverse_mapping": true
  },

  "inbounds": [
    {
      "type": "tun",
      "tag": "tun-in",
      "interface_name": "tun0",
      "address": [
        "172.19.0.1/30"
      ],
      "auto_route": true,
      "dns_mode": "hijack"
    }
  ],

  "outbounds": [
    {
      "type": "direct",
      "tag": "direct"
    },
    {
      "type": "block",
      "tag": "block"
    }
  ],

  "route": {
    "auto_detect_interface": true,
    "rules": [
      {
        "action": "sniff"
      },
      {
        "protocol": [
          "dns"
        ],
        "action": "hijack-dns"
      }
    ],

    "final": "block"
  }
}
EOF

cat <<'EOF' >"$configdir/0001-global-allow.json"
{
  "route": {
    "rules": [
      {
        "domain_suffix": [
          "falundafa.org",
          "91-226-221-47.sslip.io",
          "time.grapheneos.org",
          "connectivitycheck.grapheneos.network",
          "agnss.goog"
        ],
        "ip_cidr": [
          "10.0.2.2",
          "10.0.2.3"
        ],
        "action": "route",
        "outbound": "direct"
      }
    ]
  }
}
EOF

cat <<'EOF' >"$configdir/1000-Signal-Phone-Message-Update.json"
{
  "route": {
    "rules": [
      {
        "package_name": [
          "org.thoughtcrime.securesms",
          "com.android.messaging",
          "com.android.phone",
          "com.android.mms.service",
          "com.samsung.slsi.telephony.oem.oemrilhookservice",
          "com.android.stk",
          "com.android.ons",
          "com.android.providers.telephony",
          "com.android.telephony.imsmedia",
          "app.seamlessupdate.client"
        ],
        "action": "route",
        "outbound": "direct"
      }
    ]
  }
}
EOF

echo '========CONFIG========'
for file in "$configdir"/*; do
  [[ -f "$file" ]] || continue
  echo "========FILE '$file'========"
  cat "$file"
done

echo "========SING-BOX CHECKING CONFIGS========"
/system/bin/sing-box -C "$configdir" check || stop sing-box
if ! /system/bin/sing-box -C "$configdir" check; then
  echo "========ERROR: Invalid sing-box configuration========"
  stop sing-box
  exit 1
fi

echo "========SING-BOX LOGS START========"

exec /system/bin/sing-box -C "$configdir" run
