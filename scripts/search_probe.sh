#!/bin/bash
set -eu
sw_vers; sysctl -n machdep.cpu.brand_string hw.ncpu
cc -O1 -o /tmp/search_probe scripts/search_probe.c
echo "== open"; /tmp/search_probe
rules='(version 1)(deny default)(allow file-read*)(allow file-write*)(allow process-fork)(allow process-exec)(allow sysctl-read (sysctl-name "hw.ncpu"))(allow signal (target same-sandbox))(deny process-info*)(allow process-info* (target same-sandbox))'
echo "== sandbox"; sandbox-exec -p "$rules" /tmp/search_probe
