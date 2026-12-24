"""Tries which names and lookups work in a macOS sandbox with one open port."""
import os, re, shutil, socket, subprocess, sys, tempfile, time

D = os.path.realpath(tempfile.mkdtemp())
SOURCE = open('crates/halter-core/src/sandbox/seatbelt.rs').read()
BASE = f"""(version 1)
(deny default)
(deny process-info*)
(allow process-info* (target same-sandbox))
(allow process-fork)
(allow process-exec)
(allow signal (target same-sandbox))
(allow file-read*)
(allow file-write* (subpath "{D}"))
(allow file-write-data (path "/dev/null"))
(allow sysctl-read (sysctl-name-prefix "hw.") (sysctl-name "kern.argmax") (sysctl-name "kern.hostname") (sysctl-name "kern.osrelease") (sysctl-name "kern.ostype") (sysctl-name "kern.osversion") (sysctl-name "kern.osproductversion") (sysctl-name "kern.version") (sysctl-name "kern.maxfilesperproc"))
(allow mach-lookup (global-name "com.apple.system.opendirectoryd.libinfo") (global-name "com.apple.bsd.dirhelper"))
(allow ipc-posix-sem)
"""
use = lambda p: f'(allow network-outbound (remote ip "localhost:{p}"))\n'
serve = lambda p: use(p) + f'(allow network-bind (local ip "*:{p}"))\n(allow network-inbound (local ip "localhost:{p}"))\n'
DNS = '(allow network-outbound (literal "/private/var/run/mDNSResponder"))\n'
def run(profile, *argv):
    began = time.time()
    try:
        done = subprocess.run(['/usr/bin/sandbox-exec', '-p', profile, *argv], capture_output=True, text=True, timeout=20)
        out = (done.stdout + done.stderr).strip()[-260:]
    except subprocess.TimeoutExpired: out = 'TIMED OUT'
    return f'{out!r} ({time.time() - began:.2f}s)'
def say(name, value): print(f'## {name}: {value}', flush=True)

SERVER = "import socket,sys,time\ns=socket.socket(socket.AF_INET6 if ':' in sys.argv[1] else socket.AF_INET)\ns.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)\ns.bind((sys.argv[1],int(sys.argv[2])));s.listen(9);print('up',flush=True)\nwhile True:\n c,_=s.accept();c.sendall(b'HTTP/1.0 200 OK\\r\\n\\r\\nhello');c.close()\n"
def server(host, port, profile=None):
    start = ['/usr/bin/sandbox-exec', '-p', profile] if profile else []
    p = subprocess.Popen([*start, PY, '-c', SERVER, host, str(port)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return p, p.stdout.readline().strip()
PY = os.path.realpath(sys.executable)
NODE = shutil.which('node')
LOOK = "import socket\ntry: print(sorted({a[4][0] for a in socket.getaddrinfo('localhost', 3000)}))\nexcept OSError as e: print(e)"
p, line = server('127.0.0.1', 3000, BASE + serve(3000)); say('server', line)
for name, extra in (('port only', use(3000)), ('with the name service', use(3000) + DNS)):
    profile = BASE + extra
    say(f'{name}: python looks up localhost', run(profile, PY, '-c', LOOK))
    say(f'{name}: system python', run(profile, '/usr/bin/python3', '-c', LOOK))
    say(f'{name}: perl', run(profile, '/usr/bin/perl', '-e', 'print defined(gethostbyname("localhost")) ? "found" : "not found"'))
    say(f'{name}: curl localhost', run(profile, '/usr/bin/curl', '-sS', '--noproxy', '*', 'http://localhost:3000/'))
    say(f'{name}: curl address', run(profile, '/usr/bin/curl', '-sS', '--noproxy', '*', 'http://127.0.0.1:3000/'))
    say(f'{name}: node looks up', run(profile, NODE, '-e', "require('dns').lookup('localhost',{all:true},(e,a)=>console.log(e?e.code:JSON.stringify(a)))"))
    say(f'{name}: node fetch', run(profile, NODE, '-e', "fetch('http://localhost:3000/').then(r=>r.text()).then(console.log,e=>console.log(String(e.cause)))"))
    say(f'{name}: a name outside', run(profile, PY, '-c', LOOK.replace('localhost', 'example.com')))
say('node serves localhost', run(BASE + serve(3001), NODE, '-e', "const s=require('http').createServer().on('error',e=>console.log(e.code)).listen(3001,'localhost',()=>{console.log(JSON.stringify(s.address()));s.close()})"))
def lsof():
    began = time.time()
    done = subprocess.run(['/usr/sbin/lsof', '-nPwb', '-sTCP:LISTEN', '-Fpn', '-iTCP:3000,3002'], capture_output=True, text=True, env={}, stdin=subprocess.DEVNULL)
    return f'{done.returncode} {done.stdout!r} {done.stderr!r} ({time.time() - began:.2f}s)'
say('pid of sandbox-exec', p.pid); say('lsof', lsof())
q, line = server('0.0.0.0', 3000); say('another takes every address', line); say('lsof', lsof())
r, line = server('::1', 3000); say('another takes ::1', line); say('lsof', lsof())
def bind(host, port):
    s = socket.socket(socket.AF_INET6 if ':' in host else socket.AF_INET); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try: s.bind((host, port)); s.listen(); return 'bound'
    except OSError as e: return str(e)
    finally: s.close()
w, line = server('0.0.0.0', 3002); say('127.0.0.1 beside every address', bind('127.0.0.1', 3002)); say('::1 beside it', bind('::1', 3002))
for each in (p, q, r, w): each.kill()
