#!/usr/bin/env bash
# Lets nothing in from outside but ssh. Docker opens ports past the usual rules, so it gets a rule of its own.
set -euo pipefail
out="$(ip route show default | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -1)"
iptables -C DOCKER-USER -i "$out" -m conntrack --ctstate NEW -j DROP 2>/dev/null && exit 0
iptables -I DOCKER-USER -i "$out" -m conntrack --ctstate NEW -j DROP
for table in iptables ip6tables; do
  $table -A INPUT -i "$out" -p tcp --dport 22 -j ACCEPT
  $table -A INPUT -i "$out" -m conntrack --ctstate NEW -p tcp -j DROP
  $table -A INPUT -i "$out" -m conntrack --ctstate NEW -p udp -j DROP
done
