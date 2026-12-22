"""Times the ways to store a workspace's files with git update-index."""
import ctypes, os, random, shutil, subprocess, sys, time
from pathlib import Path
N=int(sys.argv[1]); names=sys.argv[2].split(","); root=Path(sys.argv[3]); git=shutil.which("git")
W=root/"w"; S=root/"s"
if not W.exists():
    r=random.Random(1); words=[("w%d"%i) for i in range(2000)]
    t=time.time()
    for i in range(N):
        d=W/f"d{i//1000}"/f"e{i//50%20}"
        if i%50==0: d.mkdir(parents=True,exist_ok=True)
        (d/f"f{i}.txt").write_text(f"file {i}\n"+"\n".join(" ".join(r.choices(words,k=8)) for _ in range(25)))
    print(f"made {N} files in {time.time()-t:.1f}s",flush=True)
paths=[str(p.relative_to(W)) for p in sorted(W.rglob("*.txt"))]
def env(more):
    s=[("core.hooksPath","/dev/null"),("core.fsmonitor","false"),("core.attributesFile","/dev/null"),("core.autocrlf","false"),("index.version","2"),("gc.auto","0"),("maintenance.auto","false")]+more
    e={"GIT_DIR":str(S),"GIT_CONFIG_GLOBAL":"/dev/null","GIT_CONFIG_NOSYSTEM":"1","GIT_WORK_TREE":str(W),"LC_ALL":"C","GIT_CONFIG_COUNT":str(len(s))}
    for i,(k,v) in enumerate(s): e[f"GIT_CONFIG_KEY_{i}"]=k; e[f"GIT_CONFIG_VALUE_{i}"]=v
    return e
def whole():
    c=ctypes.CDLL(None,use_errno=True)
    if sys.platform=="darwin": r=c.sync_volume_np(str(S).encode(),3)
    else:
        f=os.open(S,os.O_RDONLY); r=c.syncfs(f); os.close(f)
    assert r==0,(r,ctypes.get_errno())
V={"batch":([("core.fsync","all"),("core.fsyncMethod","batch")],None),
   "each":([("core.fsync","all"),("core.fsyncMethod","fsync")],None),
   "none":([("core.fsync","none")],None),
   "none+volume":([("core.fsync","none")],whole),
   "pack":([("core.fsync","all"),("core.fsyncMethod","batch"),("core.bigFileThreshold","1")],None)}
for n in names:
    more,after=V[n]; shutil.rmtree(S,ignore_errors=True); subprocess.run([git,"init","-q","--bare",str(S)],check=True,stdout=subprocess.DEVNULL)
    e=env(more); t=time.time()
    for i in range(0,len(paths),5000):
        subprocess.run([git,"update-index","--add","--remove","--replace","-z","--stdin"],input="\0".join(paths[i:i+5000]).encode()+b"\0",env=e,cwd=W,check=True)
        if after: after()
    d=time.time()-t; t2=time.time()
    tree=subprocess.run([git,"write-tree"],env=e,check=True,capture_output=True).stdout.decode().strip(); w=time.time()-t2
    c=subprocess.run([git,"count-objects","-v"],env=e,capture_output=True,text=True).stdout.split("\n")
    print(f"{n:12} {N} files: store {d:.1f}s, tree {w:.1f}s {tree[:8]} | {' '.join(x for x in c if x[:4] in ('coun','pack','size','in-p'))}",flush=True)
