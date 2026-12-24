#!/bin/bash
# Runs the pause tests once in the open, and then side by side.
set -u
cargo test -q -p halter-core --lib --all-features -- process_lists pause jobs || exit 1
cargo test -p halter-harness --bins --test sandbox --all-features -- pause
echo "first: exit $?"
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in 1 2 3 4; do
  for k in 1 2 3 4; do ("../../$b" pause > /tmp/run$k.txt 2>&1; echo "exit $?" >> /tmp/run$k.txt) & done; wait
  grep -h -E 'FAILED|panicked|^exit|NotPaused|finished in' -A1 /tmp/run?.txt | grep -v '^--' | sort | uniq -c | sort -rn | head -30
done
true
timed() { python3 - "$@" <<'PY'
import subprocess,sys,time
from concurrent.futures import ThreadPoolExecutor as T
for beside in (1,10):
    def one(_):
        out=[]
        for _ in range(8):
            t=time.monotonic(); r=subprocess.run(sys.argv[1:],capture_output=True); out.append((time.monotonic()-t)*1000)
        return out,len(r.stdout.split())
    with T(beside) as p: rs=list(p.map(one,range(beside)))
    ts=sorted(x for r in rs for x in r[0]); print(' '.join(sys.argv[1:]),beside,'at once: median %.1f ms, longest %.1f ms, %d words'%(ts[len(ts)//2],ts[-1],rs[0][1]))
PY
}
timed /usr/bin/true; timed /bin/ps -A -o pid=; timed /bin/ps -ax -o pid=; timed /usr/bin/pgrep -a .; timed /usr/sbin/sysctl -n kern.maxproc
