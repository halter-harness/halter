"""A throwaway check of which profile rules decide what one process learns of another."""
import ctypes, os, re, subprocess, sys, tempfile, time

source = open('crates/halter-core/src/sandbox/seatbelt.rs').read()
base = re.search(r'const BASE_RULES: &str = r#"(.*?)"#;', source, re.S).group(1)
work = os.path.realpath(tempfile.mkdtemp())
base += f'(allow process-exec)\n(allow file-read*)\n(allow file-write* (subpath "{work}"))\n'
python = os.path.realpath(sys.executable)

READ = r"""
import ctypes, os, subprocess, sys, time
l = ctypes.CDLL(None, use_errno=True)
def by_number(kind, pid):
    m = (ctypes.c_int * 3)(1, kind, pid); b = ctypes.create_string_buffer(1 << 20); n = ctypes.c_size_t(1 << 20)
    r = l.sysctl(m, 3, b, ctypes.byref(n), None, 0)
    return 'SEEN' if b'made-up' in b.raw else 'called' if r == 0 else 'errno %d' % ctypes.get_errno()
def by_name(name):
    b = ctypes.create_string_buffer(1 << 20); n = ctypes.c_size_t(1 << 20)
    r = l.sysctlbyname(name.encode(), b, ctypes.byref(n), None, 0)
    return 'SEEN' if b'made-up' in b.raw else 'called' if r == 0 else 'errno %d' % ctypes.get_errno()
other = int(sys.argv[1]); os.environ['X'] = 'y'
child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(9)'], env={**os.environ, 'MINE': 'made-up'}); time.sleep(.3)
print('other', by_number(49, other), by_number(38, other), by_name('kern.procargs2.%d' % other), by_name('kern.procargs2'),
      '| self', by_number(49, os.getpid()), '| child', by_number(49, child.pid))
port = ctypes.c_uint(); me = ctypes.c_uint.in_dll(l, 'mach_task_self_')
for f in ('task_for_pid', 'task_read_for_pid', 'task_name_for_pid', 'task_inspect_for_pid'):
    if hasattr(l, f): print('  ', f, getattr(l, f)(me, other, ctypes.byref(port)), end='')
print(); child.kill()
"""
def run(profile, *argv):
    try:
        done = subprocess.run(['/usr/bin/sandbox-exec', '-p', profile, *argv], capture_output=True, text=True, timeout=25, cwd=work)
        return (done.stdout.strip() + (' // ' + done.stderr.strip()[-200:] if done.returncode else '')).strip()
    except subprocess.TimeoutExpired: return 'TIMED OUT'

open(f'{work}/v.c', 'w').write('#include <unistd.h>\nint main(){sleep(600);}')
subprocess.run(['cc', '-o', f'{work}/v', f'{work}/v.c'], check=True)
subprocess.run(['cp', f'{work}/v', f'{work}/vr'], check=True)
print('sign', subprocess.run(['codesign', '-f', '-s', '-', '-o', 'runtime', f'{work}/vr'], capture_output=True, text=True).stderr.strip())
env = {**os.environ, 'KEY': 'made-up'}
plain = subprocess.Popen([f'{work}/v'], env=env)
runtime = subprocess.Popen([f'{work}/vr'], env=env)
inside = subprocess.Popen(['/usr/bin/sandbox-exec', '-p', base, f'{work}/v'], env=env)
time.sleep(1)
subprocess.run(['sw_vers']); print(os.uname().machine)
print('no sandbox:', subprocess.run([python, '-c', READ, str(plain.pid)], capture_output=True, text=True).stdout.strip())
gone = base.replace('(allow process-info* (target same-sandbox))\n', '')
assert gone != base
DENY = '(deny process-info*)'; SAME = '(allow process-info* (target same-sandbox))'
cases = {'as it is': base, 'deny then allow same': gone + DENY + SAME, 'allow same then deny': gone + SAME + DENY, 'deny only': gone + DENY,
  'deny pidinfo then allow pidinfo same': gone + '(deny process-info-pidinfo)(allow process-info-pidinfo (target same-sandbox))',
  'deny then allow self': gone + DENY + '(allow process-info* (target self))', 'deny then allow self and children': gone + DENY + '(allow process-info* (target self))(allow process-info* (target children))',
  'deny then allow same, blanket sysctl': gone + DENY + SAME + '(allow sysctl-read)', 'deny first line': gone.replace('(deny default)', '(deny default)\n' + DENY + SAME),
  'deny others then': gone + '(deny process-info* (target others))' + SAME, 'reader': '(version 1)(deny default)(allow process-exec)(allow file-read*)(allow process-fork)(allow sysctl-read)' + DENY}
from concurrent.futures import ThreadPoolExecutor
def show(cases):
    with ThreadPoolExecutor(3) as pool:
        for name, seen in zip(cases, pool.map(lambda c: run(c, python, '-c', READ, str(plain.pid)), cases.values())):
            print(f'## {name}: {seen.splitlines()[0] if seen else seen}', flush=True)
show(cases)
gone += DENY + SAME
second = subprocess.Popen(['/usr/bin/sandbox-exec', '-p', gone, f'{work}/v'], env=env); time.sleep(.5)
print('## same profile, other sandbox:', run(gone, python, '-c', READ, str(second.pid)))
print('## runtime-signed other:', run(gone, python, '-c', READ, str(runtime.pid)))
print('## other in its own sandbox:', run(gone, python, '-c', READ, str(inside.pid)))
subprocess.run(['launchctl', 'setenv', 'MADE_UP_SET', 'made-up'])
gui = f'gui/{os.getuid()}'
for target in (gui, f'user/{os.getuid()}', 'system', f'pid/{plain.pid}', gui + '/com.apple.Finder'):
    out = run(gone, '/bin/launchctl', 'print', target); lines = out.splitlines()
    near = [' / '.join(x.strip() for x in lines[max(0, i - 3):i + 1]) for i, line in enumerate(lines) if 'made-up' in line]
    print(f'## launchctl print {target}: {len(out)} letters, {near[:2]} {out[:90]!r}', flush=True)
import glob
found = set()
for path in glob.glob('/System/Library/Sandbox/Profiles/*.sb') + glob.glob('/usr/share/sandbox/*.sb') + glob.glob('/System/Library/**/*.sb', recursive=True):
    found |= set(re.findall(r'\((?:allow|deny)\s+([a-z][a-z0-9*-]+)', open(path, errors='replace').read()))
print(len(found), 'operations named in the profiles of the system')
def denied(operation):
    out = run(gone + f'(deny {operation})', '/bin/launchctl', 'print', gui)
    return 'SEEN' if 'made-up' in out else out[-110:].replace('\n', ' ')
with ThreadPoolExecutor(6) as pool: ends = dict(zip(sorted(found), pool.map(denied, sorted(found))))
print('still seen with', ' '.join(o for o, e in ends.items() if e == 'SEEN'))
for o, e in ends.items():
    if e != 'SEEN': print('  not seen with', o, '|', e)
run(gone, '/bin/launchctl', 'getenv', 'MADE_UP_SET'); run(gone, '/bin/launchctl', 'print', gui)
print('denials of launchctl:', subprocess.run(['log', 'show', '--last', '1m', '--predicate', 'eventMessage CONTAINS "launchctl" AND eventMessage CONTAINS "deny"', '--style', 'compact'], capture_output=True, text=True).stdout[-900:])
subprocess.run(['cp', '/bin/launchctl', f'{work}/lc']); out = run(gone, f'{work}/lc', 'print', gui); print('## a copy:', 'SEEN' if 'made-up' in out else out[-100:])
OWN = """
import subprocess, sys
print('psutil-like', end=' ')
import ctypes, os
l = ctypes.CDLL(None, use_errno=True); b = ctypes.create_string_buffer(4096)
child = subprocess.Popen(['/bin/sleep', '5'])
for pid in (os.getpid(), child.pid, int(sys.argv[1])):
    print([l.proc_pidinfo(pid, k, ctypes.c_uint64(0), b, 4096) for k in (2, 3, 4, 9)], l.proc_pidpath(pid, b, 4096), l.proc_name(pid, b, 4096), end=' ; ')
child.kill()
"""
for name, profile in {'as it is': base, 'deny then allow same': gone}.items(): print('## own', name, run(profile, python, '-c', OWN, str(plain.pid)))
closed = gone
for tool in (['node', '-e', 'console.log(process.title, process.argv.length)'], ['java', '-version'], ['go', 'version'], ['ruby', '-e', 'puts $0'],
             ['git', '--version'], ['cargo', '--version'], [python, '-c', 'import multiprocessing as m; print(m.cpu_count(), __import__("sys").argv)'],
             ['swift', '--version'], ['/bin/bash', '-c', 'echo ok']):
    print('tool', tool[0].split('/')[-1], '|', run(closed, '/usr/bin/env', *tool)[-160:].replace('\n', ' '), flush=True)
for p in (plain, runtime): p.kill()
inside.kill(); subprocess.run(['pkill', '-f', f'{work}/v'])
print('last denials:', subprocess.run(['log', 'show', '--last', '2m', '--predicate', 'sender == "Sandbox" AND eventMessage CONTAINS "procargs"', '--style', 'compact'], capture_output=True, text=True).stdout[-1500:])
