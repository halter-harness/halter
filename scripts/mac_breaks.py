"""mac_breaks.py <breaks.json> <part>/<parts>: tries each break on this Mac and says whether a test caught it."""
import json,subprocess,sys,os,time
ms=json.load(open(sys.argv[1])); i,n=map(int,sys.argv[2].split('/'))
def run(c,limit):
    p=subprocess.Popen(c,shell=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,start_new_session=True)
    try: o,_=p.communicate(timeout=limit); return p.returncode,o.decode(errors='replace')
    except subprocess.TimeoutExpired:
        os.killpg(p.pid,9); p.communicate(); return 'timeout',''
for m in ms[i::n]:
    subprocess.run(['patch','-p0','-s'],input=m['diff'],text=True,check=True)
    began=time.time(); verdict='MISSED'
    for c in m['tests']:
        code,o=run(c,150)
        if code=='timeout': verdict='timeout'; break
        if code: print(o[-60000:])
        if code: verdict='unviable' if 'could not compile' in o else 'caught '+' '.join(l.split()[1] for l in o.splitlines() if l.endswith('FAILED') and l.startswith('test '))[:200]; break
    subprocess.run(['git','checkout','-q','--',m['file']],check=True); os.utime(m['file'])
    print('BREAK',verdict,'|',m['name'],round(time.time()-began),flush=True)
