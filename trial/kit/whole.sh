#!/usr/bin/env bash
# The complete path on one machine, as root: this machine plays the Mac and the server, and cloud.py plays Linode and DeepSeek.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; cd /root
command -v sshd >/dev/null || apt-get install -y -q openssh-server >/dev/null; mkdir -p /run/sshd /root/.ssh; systemctl start ssh || /usr/sbin/sshd
touch "$here/dry"; python3 "$here/cloud.py" & cloud=$!; sleep 1
mkdir -p /root/mac; echo 'export DEEPSEEK_API_KEY=dk' > /root/mac/.halter-keys
HOME=/root/mac LINODE_API=http://127.0.0.1:4055 DEEPSEEK_API=http://127.0.0.1:4055 PAUSE=10 bash "$here/start.sh" <<< tok; echo "start.sh ended with $?"
sleep 3; echo "=== the cloud was asked"; cut -c1-200 /root/cloud.log; ls -la /root/mac /root/mac/Downloads
mkdir /root/look; tar xzf /root/mac/Downloads/desktop-test-results.tar.gz -C /root/look; cd /root/look/logs; ls | head -50; cat count.txt times.txt; tail -20 test.log | cut -c1-300
echo "=== trials"; cut -c1-330 trials.jsonl; echo "=== one"; find code.mb-10.0 -type f -size +0 | head; head -c 5000 code.mb-10.0/instance.json
echo "=== long job, what it showed"; find code.cdb-g02.0 -name "trajectory*.json" | head -1 | xargs -r head -c 9000
echo; echo "=== failed"; for f in */run.log; do grep -q "graded, no single" "$f" || { echo "-- $f"; grep -vE "Fetching|alias " "$f" | tail -12 | cut -c1-400; }; done
free -g | head -2; df -h / | tail -1; ss -ltnp | grep -v 127.0.0 | cut -c1-120 | head -20
