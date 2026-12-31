"""Measuring stand-in: a proxy that opens TLS for every host, notes where a stand-in key turns up,
swaps it in one header, and answers as a made-up server that repeats every header and the body."""
import base64, datetime, gzip, ipaddress, json, os, random, re, socket, ssl, string, subprocess, sys, threading
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID

def stand_in(real):
    keep = re.match(r'(github_pat_|gh[pousr]_|npm_|sk-ant-api03-|sk-proj-|sk-|glpat-|pypi-|cio|AKIA)?', real).group(0)
    pick = lambda c: random.choice(string.ascii_lowercase if c.islower() else string.ascii_uppercase if c.isupper() else string.digits) if c.isalnum() else c
    return keep + ''.join(pick(c) for c in real[len(keep):])

class CA:
    def __init__(s, folder):
        s.folder = folder; s.key = ec.generate_private_key(ec.SECP256R1()); s.leafs = {}
        n = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, 'Halter test')]); now = datetime.datetime.now(datetime.timezone.utc)
        s.cert = (x509.CertificateBuilder().subject_name(n).issuer_name(n).public_key(s.key.public_key()).serial_number(x509.random_serial_number())
          .not_valid_before(now-datetime.timedelta(hours=1)).not_valid_after(now+datetime.timedelta(days=1))
          .add_extension(x509.BasicConstraints(True, 0), True).add_extension(x509.KeyUsage(True,False,False,False,False,True,True,False,False), True)
          .add_extension(x509.SubjectKeyIdentifier.from_public_key(s.key.public_key()), False).sign(s.key, hashes.SHA256()))
        s.pem = s.cert.public_bytes(serialization.Encoding.PEM); s.path = folder+'/bundle.pem'
        open(s.path,'wb').write(s.pem)
        s.leaf_key = ec.generate_private_key(ec.SECP256R1())
    def ctx(s, host):
        if host not in s.leafs:
            now = datetime.datetime.now(datetime.timezone.utc)
            c = (x509.CertificateBuilder().subject_name(x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, host[:60])])).issuer_name(s.cert.subject).public_key(s.leaf_key.public_key())
              .serial_number(x509.random_serial_number()).not_valid_before(now-datetime.timedelta(hours=1)).not_valid_after(now+datetime.timedelta(hours=20))
              .add_extension(x509.SubjectAlternativeName([x509.DNSName(host)]), False).add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), False)
              .add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(s.key.public_key()), False).add_extension(x509.BasicConstraints(False, None), True).sign(s.key, hashes.SHA256()))
            p = f'{s.folder}/{host}.pem'
            open(p,'wb').write(c.public_bytes(serialization.Encoding.PEM)+s.leaf_key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
            k = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); k.load_cert_chain(p); k.set_alpn_protocols(['http/1.1']); s.leafs[host] = k
        return s.leafs[host]

def head(f):
    first = f.readline().decode('latin1').rstrip('\r\n')
    if not first: return None, []
    hs = []
    while True:
        l = f.readline().decode('latin1').rstrip('\r\n')
        if not l: break
        k, _, v = l.partition(':'); hs.append((k, v.strip()))
    return first, hs

def body(f, hs):
    d = {k.lower(): v for k, v in hs}
    if 'chunked' in d.get('transfer-encoding',''):
        out = b''
        while True:
            n = int(f.readline().split(b';')[0], 16)
            if not n: f.readline(); return out
            out += f.read(n); f.readline()
    return f.read(int(d.get('content-length', 0)))

class Proxy:
    def __init__(s, folder, real, fake):
        s.ca = CA(folder); s.real, s.fake, s.seen, s.fail = real, fake, [], []
        s.l = socket.create_server(('127.0.0.1', 0)); s.port = s.l.getsockname()[1]
        threading.Thread(target=s.run, daemon=True).start()
    def run(s):
        while True:
            c, _ = s.l.accept(); threading.Thread(target=s.one, args=(c,), daemon=True).start()
    def swap(s, k, v):
        """The one place a key may stand: the whole of a header's value, after a scheme word, or as the password of Basic."""
        if v == s.fake: return s.real, 'whole value'
        m = re.fullmatch(r'(\S+) +(\S+)', v)
        if m and m[2] == s.fake: return f'{m[1]} {s.real}', f'after "{m[1]}"'
        if m and m[1].lower() == 'basic':
            try: u, _, p = base64.b64decode(m[2]).decode().partition(':')
            except Exception: return v, None
            if p == s.fake: return 'Basic '+base64.b64encode(f'{u}:{s.real}'.encode()).decode(), 'Basic password'
            if u == s.fake: return 'Basic '+base64.b64encode(f'{s.real}:{p}'.encode()).decode(), 'Basic user name'
        return v, None
    def one(s, c):
        host = '?'
        try:
            f = c.makefile('rb'); first, _ = head(f)
            if not first: return
            if not first.startswith('CONNECT'): s.fail.append('plain http '+first); c.close(); return
            host = first.split()[1].rsplit(':',1)[0]; c.sendall(b'HTTP/1.1 200 ok\r\n\r\n')
            t = s.ca.ctx(host).wrap_socket(c, server_side=True); f = t.makefile('rb')
            while True:
                first, hs = head(f)
                if not first: return
                b = body(f, hs); places = []; sent = []
                for k, v in hs:
                    n, how = s.swap(k, v); sent.append((k, n))
                    if how: places.append(f'{k}: {how}')
                    elif s.fake in v: places.append(f'{k}: INSIDE, not swapped')
                if s.fake.encode() in b: places.append('BODY')
                if s.fake in first: places.append('URL')
                sig = [v.split()[0] for k, v in hs if k.lower()=='authorization' and not places]
                s.seen.append((host, first.split(' HTTP')[0][:70], places or sig))
                authed = any(k.lower() in ('authorization','x-api-key','private-token') for k,_ in hs)
                git = '/info/refs' in first
                if git and not authed:
                    t.sendall(b'HTTP/1.1 401 no\r\nWWW-Authenticate: Basic realm="x"\r\nContent-Length: 0\r\n\r\n'); continue
                ans = json.dumps({'login':'made-up','username':'made-up','ok':True,'id':1,'data':[],'echo':dict(sent),'echo_body':b.decode('latin1')[:2000]}).encode()
                # the scrub: same length in, same length out
                r64 = lambda x: base64.b64encode(x.encode())
                ans2 = ans.replace(s.real.encode(), s.fake.encode())
                for (k, v), (_, n) in zip(hs, sent):
                    if v != n: ans2 = ans2.replace(n.split()[-1].encode(), v.split()[-1].encode())
                assert len(ans) == len(ans2)
                t.sendall(b'HTTP/1.1 200 ok\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n' % len(ans2) + (b'' if first.startswith('HEAD') else ans2))
        except Exception as e: s.fail.append(f'{host}: {type(e).__name__} {str(e)[:90]}')
        finally:
            try: c.close()
            except Exception: pass

def env_for(p, extra):
    u = f'http://127.0.0.1:{p.port}'; e = {k: os.environ[k] for k in ('PATH','HOME','LANG','TERM','TMPDIR') if k in os.environ}
    for k in ('HTTP_PROXY','HTTPS_PROXY','ALL_PROXY'): e[k] = e[k.lower()] = u
    e['NODE_USE_ENV_PROXY'] = '1'
    for k in ('SSL_CERT_FILE','CURL_CA_BUNDLE','REQUESTS_CA_BUNDLE','NODE_EXTRA_CA_CERTS','GIT_SSL_CAINFO','AWS_CA_BUNDLE','CARGO_HTTP_CAINFO','PIP_CERT','npm_config_cafile','DENO_CERT'): e[k] = p.ca.path
    e.update(extra); return e

def trial(name, real, make, script, timeout=60):
    import tempfile
    d = tempfile.mkdtemp(prefix='swap-'); fake = stand_in(real); p = Proxy(d, real, fake)
    e = env_for(p, {**make(fake), 'HOME': d})
    try: r = subprocess.run(['bash','-c',script], env=e, cwd=d, capture_output=True, text=True, timeout=timeout); out, code = r.stdout+r.stderr, r.returncode
    except subprocess.TimeoutExpired as x: out, code = str(x.stdout)+str(x.stderr), 'timeout'
    print(f'== {name}: exit {code}; real key in output: {real in out}')
    for h in p.seen[-4:]: print('   ', *h)
    for h in p.fail[:2]: print('    FAIL', h)
    if code: print('    out:', out.strip()[-260:].replace('\n',' | '))
    sys.stdout.flush()
