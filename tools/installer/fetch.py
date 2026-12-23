"""Fetches single files of macOS from Apple's server, without the rest of the installer.

    python3 -I fetch.py ADDRESS INDEX.json[,INDEX.json …] - [PATTERN]       says how much it would be, fetches nothing
    python3 -I fetch.py ADDRESS INDEX.json[,INDEX.json …] OUT [PATTERN]     OUT must be outside the repository: the files are Apple's

The index comes from ranges.py and fits one build only. Each file is compared with the SHA-256 in it. ADDRESS can be a file on this computer.
"""
import sys,os,re,json,lzma,zlib,hashlib
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import remote
A,X,OUT=sys.argv[1:4]; WANT=re.compile('(?:'+(sys.argv[4] if len(sys.argv)>4 else '.*')+')$'); GAP=1<<20 # less than this between two pieces: one request
MOST=64<<20 # and no request is larger than this: a cut costs little, and it stays in memory
repo=os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),'../..'))
if OUT!='-' and (os.path.realpath(OUT)+'/').startswith(repo+'/'): sys.exit('OUT must be outside the repository')
files,parts,size=[],{},0
for p in X.split(','): d=json.load(open(p)); files+=d['files']; parts|=d['parts']; size=d['package']
files=[f for f in files if WANT.search(f[1])]; pieces=[]; uses={}
for f in files:
    p=parts[f[0]]; s,e=f[4],f[4]+f[2]; uses[f[0]+f[1]]=c=[c for c in p['chunks'] if c[0]<e and c[0]+c[1]>s]
    if p['deflated']: pieces.append(tuple(p['doors'][f[1]][:2]))
    elif c: pieces.append((c[0][2],c[-1][2]+c[-1][3]-c[0][2])) # in one, because a file is put together from one request
pieces=sorted(set(pieces)); runs=[]
for o,n in pieces:
    if runs and (o<runs[-1][1] or o-runs[-1][1]<=GAP and max(runs[-1][1],o+n)-runs[-1][0]<=MOST): runs[-1][1]=max(runs[-1][1],o+n)
    else: runs.append([o,o+n])
total=sum(b-a for a,b in runs); print(len(files),'files,',round(sum(f[2] for f in files)/1e6,1),'MB unpacked;',round(total/1e6,1),'MB to fetch in',len(runs),'requests',flush=True)
if OUT=='-': sys.exit()
os.makedirs(OUT,exist_ok=True); r=remote.file(A); right=0; there=r.size if hasattr(r,'size') else os.path.getsize(A)
if there!=size: sys.exit('this is another build than the one in the index: %d bytes instead of %d'%(there,size))
done=0; said=0
def told(n): # every tenth, for whoever waits
    global done,said; done+=n
    if done*10//total>said: said=done*10//total; print(f'  {done/1e6:.0f} of {total/1e6:.0f} MB',flush=True)
def fetch(o,n):
    if isinstance(r,remote.Remote): return r.fetch(o,n,told)
    r.seek(o); return r.read(n)
for a,b in runs:
    d=fetch(a,b-a); open_={}
    for f in files:
        c=uses[f[0]+f[1]]; p=parts[f[0]]
        if p['deflated']: # through its door
            o,n,out=p['doors'][f[1]]
            if not a<=o<b: continue
            q=zlib.decompressobj(-15).decompress(d[o-a:o-a+n]); t=b''.join(lzma.decompress(q[k[2]-out:][:k[3]]) if k[4]=='xz' else q[k[2]-out:][:k[3]] for k in c); got=t[f[4]-c[0][0]:][:f[2]]
        else:
            if not c or not a<=c[0][2]<b: continue
            t=b''
            for k in c:
                if k[2] not in open_: q=d[k[2]-a:k[2]-a+k[3]]; open_[k[2]]=lzma.decompress(q) if k[4]=='xz' else q
                t+=open_[k[2]]
            got=t[f[4]-c[0][0]:][:f[2]]
        if hashlib.sha256(got).hexdigest()!=f[3]: print('wrong:',f[1]); continue
        open(os.path.join(OUT,f[1].replace('/','__')),'wb').write(got); right+=1
print(right,'of',len(files),'files are right'); sys.exit(right!=len(files))
