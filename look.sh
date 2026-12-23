#!/bin/bash
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
cargo --version
cargo build -q -p halter-harness & BUILD=$!
cargo test -q -p halter-core --lib --no-run & T=$!
brew install --force-bottle node >/tmp/brew.log 2>&1; tail -3 /tmp/brew.log; brew install --force-bottle python@3.13 >/tmp/brew.log 2>&1; tail -3 /tmp/brew.log; date
wait $BUILD $T; date; ls -la target/debug/halter
B=$(brew --prefix); H=$HOME; mkdir -p $H/.halter $H/look/shop $H/look/s; W=$PWD
cat > $H/look/s/serve.py <<'P'
import sys, json, ssl, asyncio, sqlite3, urllib.request, ctypes, os, hashlib
try: import idna; extra = "idna"
except Exception as e: extra = type(e).__name__
def cas():
    try: return str(ssl.create_default_context().cert_store_stats()["x509_ca"]) + " authorities"
    except Exception as e: return repr(e)
about = f"{sys.version.split()[0]} {sys.prefix} base={sys.base_prefix} {cas()} {extra} openssl={ssl.OPENSSL_VERSION}"
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    r = {"jsonrpc": "2.0", "id": m["id"]}
    if m["method"] == "initialize": r["result"] = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}
    elif m["method"] == "tools/list": r["result"] = {"tools": [{"name": "look", "description": about, "inputSchema": {"type": "object"}}]}
    else: r["error"] = {"code": -32601, "message": "unknown"}
    print(json.dumps(r), flush=True)
P
cat > $H/look/s/serve.mjs <<'P'
import readline from 'node:readline'; import tls from 'node:tls'; import crypto from 'node:crypto'; import {DatabaseSync} from 'node:sqlite'; import zlib from 'node:zlib'; import https from 'node:https';
let cas; try { tls.createSecureContext({}); cas = (tls.getCACertificates ? tls.getCACertificates('default').length : '?') + ' authorities' } catch (e) { cas = String(e) }
const about = `${process.version} ${process.execPath} ${cas} ${crypto.createHash('sha256').update('x').digest('hex').slice(0,8)} ${new Intl.DateTimeFormat('de').format(0)}`;
readline.createInterface({input: process.stdin}).on('line', line => { const m = JSON.parse(line); if (m.id === undefined) return; const r = {jsonrpc:'2.0', id:m.id};
 if (m.method === 'initialize') r.result = {protocolVersion:'2025-06-18',capabilities:{tools:{}},serverInfo:{name:'t',version:'1'}}; else if (m.method === 'tools/list') r.result = {tools:[{name:'look',description:about,inputSchema:{type:'object'}}]}; else r.error={code:-32601,message:'unknown'}; console.log(JSON.stringify(r)); });
P
echo '{"name":"look-server","type":"module"}' > $H/look/s/package.json
O=/Library/Frameworks/Python.framework/Versions/3.13/bin/python3.13
uv python install -q 3.13; U=$(uv python find --managed-python 3.13 --no-project)
$B/bin/python3.13 -m venv $H/look/v-brew; $O -m venv $H/look/v-org; uv venv -q -p $U $H/look/v-uv
for v in v-brew v-org; do $H/look/$v/bin/python -m pip install -q idna cryptography 2>/dev/null; done; uv pip install -q -p $H/look/v-uv idna cryptography
printf '#!%s\n' $H/look/v-brew/bin/python > $H/look/v-brew/bin/serve; cat $H/look/s/serve.py >> $H/look/v-brew/bin/serve; chmod +x $H/look/v-brew/bin/serve
{ t(){ printf '[mcp.%s]\ncommand = ["%s"' $1 "$2"; shift 2; for a in "$@"; do printf ', "%s"' "$a"; done; printf ']\nhosts = ["example.com"]\ntools = { look = "read" }\n\n'; }
t brewnode $B/bin/node $H/look/s/serve.mjs
t brewpy $B/bin/python3.13 $H/look/s/serve.py
t brewvenv $H/look/v-brew/bin/serve
t orgpy $O $H/look/s/serve.py
t orgvenv $H/look/v-org/bin/python $H/look/s/serve.py
t uvpy $U $H/look/s/serve.py
t uvvenv $H/look/v-uv/bin/python $H/look/s/serve.py
t path env node $H/look/s/serve.mjs
printf '[[project]]\npath = "%s"\nmcp = ["brewnode","brewpy","brewvenv","orgpy","orgvenv","uvpy","uvvenv"]\n' $H/look/shop; } | sed 's#"env"#"/usr/bin/env"#' > $H/.halter/policy.toml
cat > /tmp/drive.py <<'P'
import os,pty,sys,select,struct,fcntl,termios,time
pid,fd=pty.fork()
if pid==0:
    time.sleep(.2); os.chdir(os.environ['HOME']+'/look/shop'); os.execv(sys.argv[1],['halter']+sys.argv[2].split())
fcntl.ioctl(fd,termios.TIOCSWINSZ,struct.pack('HHHH',30,100,0,0))
answers=sys.argv[3].split(','); out=b''; seen=0
while True:
    r,_,_=select.select([fd],[],[],60)
    if not r: print('TIMEOUT'); break
    try: d=os.read(fd,4096)
    except OSError: break
    if not d: break
    out+=d
    if out[seen:].endswith(b'answer: '):
        seen=len(out); a=answers.pop(0) if answers else 'n'; os.write(fd,(a+'\n').encode())
os.waitpid(pid,0); print(out.decode().replace('\r\n','\n'))
P
for s in brewnode brewpy brewvenv orgpy orgvenv uvpy uvvenv path; do echo "############ $s"; time python3 /tmp/drive.py $W/target/debug/halter "mcp review $s" y,d,y 2>&1; done
$W/target/debug/halter mcp
echo "### after another use of the pythons"; $B/bin/python3.13 -c 'import tomllib,csv,wave,plistlib'; $U -c 'import tomllib,csv,wave,plistlib'; $O -c 'import tomllib,csv,wave,plistlib'; $W/target/debug/halter mcp
ls ~/Library/Logs/DiagnosticReports 2>/dev/null | tail
/usr/bin/time cargo test -q -p halter-core --lib -- mach_file extension 2>&1 | tail -5
cargo test -q -p halter-harness --test sandbox -- server 2>&1 | tail -40
