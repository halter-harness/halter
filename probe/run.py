import sys, os, subprocess, concurrent.futures as cf; sys.path.insert(0,'probe'); from swap import *
G='ghp_'+'aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xYzAbC'; X=G[4:]
v=lambda n: (lambda f:{n:f}); W=os.path.abspath('probe/w'); V=W+'/v/bin/'
T=[
('system curl',G,v('T'),'/usr/bin/curl -sS -H "Authorization: Bearer $T" https://api.example.com/user'),
('system git',G,v('T'),'/usr/bin/git -c credential.helper= ls-remote https://x:$T@github.com/a/b'),
('gh (Go 1.27)',G,v('GH_TOKEN'),W+'/gh api user'),
('gh as the runner has it',G,v('GH_TOKEN'),'gh --version | head -1 >&2; gh api user'),
('kubectl 1.38 (Go 1.27)',X,v('K'),W+'/kubectl --server https://k8s.example.com --token $K get --raw /version'),
('terraform 1.17.3 (Go 1.26)',X,v('TF_HTTP_PASSWORD'),'''printf 'terraform {\\n backend "http" {\\n address="https://state.example.com/s"\\n username="me"\\n }\\n}\\n' > m.tf; CHECKPOINT_DISABLE=1 '''+W+'''/terraform init -no-color'''),
('node fetch',G,v('T'),'''node -e 'fetch("https://api.example.com/x",{headers:{"x-api-key":process.env.T}}).then(r=>r.text()).then(console.log)' '''),
('npm whoami','npm_'+X,v('NPM_TOKEN'),"echo '//registry.npmjs.org/:_authToken=${NPM_TOKEN}' > .npmrc; npm whoami"),
('openai sdk (py)','sk-proj-'+X,v('OPENAI_API_KEY'),V+'''python -c 'import openai;print(openai.OpenAI(max_retries=0).models.list())' '''),
('system python3 urllib',G,v('T'),'''/usr/bin/python3 -c 'import os,urllib.request as u;print(u.urlopen(u.Request("https://api.example.com/x",headers={"Authorization":"token "+os.environ["T"]})).read())' '''),
('uv publish','pypi-'+X*3,v('UV_PUBLISH_TOKEN'),V+'''python -c '
import zipfile
z=zipfile.ZipFile("made_up_xyz-1-py3-none-any.whl","w"); d="made_up_xyz-1.dist-info/"
z.writestr(d+"METADATA","Metadata-Version: 2.1\\nName: made-up-xyz\\nVersion: 1\\n"); z.writestr(d+"WHEEL","Wheel-Version: 1.0\\nRoot-Is-Purelib: true\\nTag: py3-none-any\\n"); z.writestr(d+"RECORD","")'; uv publish *.whl'''),
('cargo reaches the index','cio'+X,v('CARGO_REGISTRY_TOKEN'),'export HOME=/Users/runner; cargo owner --list serde'),
]
def one(a):
    i,s=a; r=subprocess.run([sys.executable,__file__,str(i),s],capture_output=True,text=True); return f'[{s}] '+r.stdout+r.stderr[-300:]
if len(sys.argv)>1:
    n,r,m,c=T[int(sys.argv[1])]
    if sys.argv[2]=='trust service closed':
        c="sandbox-exec -p '(version 1)(allow default)(deny mach-lookup (global-name \"com.apple.trustd.agent\") (global-name \"com.apple.trustd\") (global-name \"com.apple.ocspd\"))' bash -c '"+c.replace("'","'\\''")+"'"
    trial(n,r,m,c,timeout=60)
else:
    with cf.ThreadPoolExecutor(3) as ex:
        for o in ex.map(one,[(i,s) for s in ('open','trust service closed') for i in range(len(T))]): print(o)
