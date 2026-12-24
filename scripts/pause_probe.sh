#!/bin/bash
# Tries whether a system call that waits can change a file while its process is stopped.
set -u
cat > /tmp/waits.py <<'P'
import ctypes, mmap, os, sys, struct, time
libc = ctypes.CDLL(None, use_errno=True)
kind, path = sys.argv[1], sys.argv[2]
f = os.open(path, os.O_RDWR)
if kind == "kevent":
    m = mmap.mmap(f, 4096, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
    at = ctypes.addressof(ctypes.c_char.from_buffer(m))
    kq = libc.kqueue()
    word = struct.unpack("Q", b"CHANGED!")[0]
    change = ctypes.create_string_buffer(struct.pack("QhHIqQ", word, -7, 1 | 16, 0, 1000, 0))
    libc.kevent.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p]
    os.write(1, b"up\n")
    libc.kevent(kq, change, 1, at, 1, None)
    os.write(1, b"back\n")
else:
    class Aio(ctypes.Structure):
        _fields_ = [("fd", ctypes.c_int), ("off", ctypes.c_int64), ("buf", ctypes.c_void_p), ("n", ctypes.c_size_t),
                    ("prio", ctypes.c_int), ("sig", ctypes.c_char * 64), ("op", ctypes.c_int)]
    big = os.open(path + ".big", os.O_RDWR | os.O_CREAT)
    n = 200_000_000
    data = ctypes.create_string_buffer(n); word = ctypes.create_string_buffer(b"CHANGED!")
    keep = []
    for i in range(15):
        a = Aio(fd=big, off=i * n, buf=ctypes.addressof(data), n=n); keep.append(a)
        r = libc.aio_write(ctypes.byref(a))
        if r: os.write(1, b"refused at %d: %d\n" % (i, ctypes.get_errno()))
    a = Aio(fd=f, off=0, buf=ctypes.addressof(word), n=8)
    r = libc.aio_write(ctypes.byref(a)); os.write(1, b"last %d %d\n" % (r, ctypes.get_errno()))
    os.write(1, b"up\n")
    time.sleep(60)
P
cat > /tmp/look.py <<'P'
import ctypes, os, signal, struct, subprocess, sys, time
libc = ctypes.CDLL(None)
class T(ctypes.Structure):
    _fields_ = [(n, ctypes.c_uint64) for n in "virt res user sys tuser tsys".split()] + [(n, ctypes.c_int32) for n in "policy faults pageins cow msgs msgr mach unix csw threads running prio".split()]
def info(p):
    t = T(); libc.proc_pidinfo(p, 4, ctypes.c_uint64(0), ctypes.byref(t), ctypes.sizeof(t))
    s = subprocess.run(["ps", "-o", "stat=", "-p", str(p)], capture_output=True, text=True).stdout.strip()
    return s, dict(unix=t.unix, csw=t.csw, running=t.running, sys=t.tsys)
for kind in ("kevent", "aio"):
    path = f"/tmp/{kind}.txt"; open(path, "wb").write(b"as it was" + b"." * 4087)
    p = subprocess.Popen([sys.executable, "/tmp/waits.py", kind, path], stdout=subprocess.PIPE)
    while True:
        l = p.stdout.readline(); print(kind, l)
        if l in (b"up\n", b""): break
    if kind == "kevent": time.sleep(0.2)
    os.kill(p.pid, signal.SIGSTOP); start = time.monotonic(); time.sleep(0.02)
    print(kind, "stopped", info(p.pid), open(path, "rb").read(9))
    for _ in range(12):
        time.sleep(0.25)
        print(kind, round(time.monotonic() - start, 2), info(p.pid), open(path, "rb").read(9))
    p.kill(); p.wait()
P
python3 /tmp/look.py
