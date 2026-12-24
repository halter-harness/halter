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
cases = {
  'as it is': '',
  'deny name': '(deny sysctl-read (sysctl-name "kern.procargs2"))',
  'deny prefix': '(deny sysctl-read (sysctl-name-prefix "kern.procargs"))',
  'deny prefix with dot': '(deny sysctl-read (sysctl-name-prefix "kern.procargs2."))',
  'deny all sysctl': '(deny sysctl-read)',
  'deny process-info of others': '(deny process-info* (target others))',
  'deny process-info': '(deny process-info*)',
  'deny then allow for the same sandbox': '(deny sysctl-read (require-all (sysctl-name-prefix "kern.procargs") (target others)))',
  'only what is listed, by deny require-not': '(deny sysctl-read (require-not (sysctl-name-prefix "hw.")))',
}
for name, rule in cases.items():
    print(f'## {name}: {run(base + rule, python, "-c", READ, str(plain.pid))}', flush=True)
blanket = base + '(allow sysctl-read)\n'
print('## blanket allow, then deny prefix:', run(blanket + cases['deny prefix'], python, '-c', READ, str(plain.pid)))
print('## runtime-signed other:', run(base, python, '-c', READ, str(runtime.pid)))
print('## other in its own sandbox:', run(base, python, '-c', READ, str(inside.pid)))
closed = base + cases['deny prefix']
for name, argv in {
  'vmmap': ['/usr/bin/vmmap', str(plain.pid)], 'gcore': ['/usr/bin/gcore', '-o', f'{work}/core', str(plain.pid)],
  'sample': ['/usr/bin/sample', str(plain.pid), '1'], 'lldb': ['/usr/bin/lldb', '-p', str(plain.pid), '-b', '-o', 'process status'],
  'launchctl env': ['/bin/launchctl', 'getenv', 'MADE_UP_SET'], 'launchctl print': ['/bin/launchctl', 'print', f'gui/{os.getuid()}'],
  'launchctl procinfo': ['/bin/launchctl', 'procinfo', str(plain.pid)], 'ps': ['/bin/ps', 'eww', '-p', str(plain.pid)],
}.items():
    if name == 'launchctl env': subprocess.run(['launchctl', 'setenv', 'MADE_UP_SET', 'made-up'])
    out = run(closed, *argv); bare = subprocess.run(argv, capture_output=True, text=True, timeout=60)
    print(f'## {name}: inside {"SEEN" if "made-up" in out else "not seen"} {out[:160]!r}; outside {"SEEN" if "made-up" in bare.stdout else "not seen"} {bare.returncode}', flush=True)
for tool in (['node', '-e', 'console.log(process.title, process.argv.length)'], ['java', '-version'], ['go', 'version'], ['ruby', '-e', 'puts $0'],
             ['git', '--version'], ['cargo', '--version'], [python, '-c', 'import multiprocessing as m; print(m.cpu_count(), __import__("sys").argv)'],
             ['swift', '--version'], ['/bin/bash', '-c', 'echo ok']):
    print('tool', tool[0].split('/')[-1], '|', run(closed, '/usr/bin/env', *tool)[-160:].replace('\n', ' '), flush=True)
for p in (plain, runtime): p.kill()
inside.kill(); subprocess.run(['pkill', '-f', f'{work}/v'])
print('last denials:', subprocess.run(['log', 'show', '--last', '2m', '--predicate', 'sender == "Sandbox" AND eventMessage CONTAINS "procargs"', '--style', 'compact'], capture_output=True, text=True).stdout[-1500:])
