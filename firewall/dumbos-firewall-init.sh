#!/system/bin/sh

IPTABLES="iptables-wrapper-1.0 ip6tables-wrapper-1.0"

for IPT in $IPTABLES; do
  # flush the table first
  "$IPT" -w -F oem_out

  # Root bypasses the interface restriction.
  "$IPT" -w -A oem_out \
    -m owner --uid-owner 0 -j RETURN
  # so does phone
  "$IPT" -w -A oem_out \
    -m owner --uid-owner 1001 -j RETURN

  # Allow packets routed through sing-box's TUN interface.
  "$IPT" -w -A oem_out \
    -o tun0 -j RETURN

  # Block all other non-root outgoing traffic.
  "$IPT" -w -A oem_out -j DROP

done
