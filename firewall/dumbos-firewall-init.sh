#!/system/bin/sh

IPTABLES="iptables-wrapper-1.0 ip6tables-wrapper-1.0"

TUN_IFACE="tun0"

for IPT in $IPTABLES; do
  # Rebuild the existing Android OEM OUTPUT hook.
  "$IPT" -w -F oem_out

  # Root bypasses this firewall.
  "$IPT" -w -A oem_out \
    -m owner --uid-owner 0 -j RETURN

  # Allow traffic routed through sing-box.
  "$IPT" -w -A oem_out \
    -o "$TUN_IFACE" -j RETURN

  # Allow loopback.
  "$IPT" -w -A oem_out \
    -o lo -j RETURN

  # Block everything else.
  "$IPT" -w -A oem_out -j DROP
done
