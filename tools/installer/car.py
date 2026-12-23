"""Reads .car files (CoreUI's catalogues of pictures) from the macOS installer. Only the standard library.

    python3 -I car.py FILE.car              one line for each picture: key, size, format, kind, packing, name
    python3 -I car.py FILE.car WORD         only those whose name or facet contains WORD

The container is a BOM store with B-trees; each picture is a "CSI" record (magic ISTC) with a header of 184 bytes, tagged values and a payload.
"""
import struct,sys,collections,zlib,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import lzfse
TAGS={0:'look',1:'element',2:'part',3:'size',4:'direction',6:'value',7:'appearance',8:'dim1',9:'dim2',10:'state',11:'layer',12:'scale',13:'locale',14:'presentation',15:'idiom',16:'subtype',17:'identifier',18:'prev value',19:'prev state',20:'width',21:'height',24:'gamut',25:'target'}
class Car:
    def __init__(s,path):
        d=s.d=open(path,'rb').read(); assert d[:8]==b'BOMStore',path
        t,_,n,_=struct.unpack_from('>IIII',d,16); c,=struct.unpack_from('>I',d,t)
        s.blocks=[struct.unpack_from('>II',d,t+4+8*i) for i in range(c)]; s.names={}; c,=struct.unpack_from('>I',d,n); p=n+4
        for _ in range(c):
            b,l=struct.unpack_from('>IB',d,p); s.names[d[p+5:p+5+l].decode()]=b; p+=5+l
        k=s.block(s.names['KEYFORMAT']); c,=struct.unpack_from('<I',k,8); s.keys=[TAGS.get(x,str(x)) for x in struct.unpack_from('<%dI'%c,k,12)]
        s.appearances={struct.unpack_from('<H',v)[0]:k.rstrip(b'\0').decode() for k,v in s.tree('APPEARANCEKEYS')}
        s.facets={}
        for k,v in s.tree('FACETKEYS'):
            c,=struct.unpack_from('<H',v,4); a=dict(struct.unpack_from('<HH',v,6+4*i) for i in range(c)); s.facets[a.get(17)]=k.decode(errors='replace')
    def block(s,n): o,l=s.blocks[n]; return s.d[o:o+l]
    def tree(s,name):
        if name not in s.names: return
        q,=struct.unpack_from('>I',s.block(s.names[name]),8)
        while True:
            p=s.block(q); leaf,c,nx=struct.unpack_from('>HHI',p)
            if leaf: break
            q,=struct.unpack_from('>I',p,12)
        while True:
            for i in range(c):
                v,k=struct.unpack_from('>II',p,12+8*i); yield s.block(k),s.block(v)
            if not nx: return
            p=s.block(nx); _,c,nx=struct.unpack_from('>HHI',p)
    def atlases(s):
        if not hasattr(s,'packed'): s.packed=[r for r in s.renditions() if r.layout==1004]
        return s.packed
    def renditions(s):
        for k,v in s.tree('RENDITIONS'): yield Rendition(s,dict(zip(s.keys,struct.unpack_from('<%dH'%len(s.keys),k))),v)
class Rendition:
    def __init__(s,car,key,v):
        s.car,s.key,s.raw=car,key,v
        s.flags,s.w,s.h,s.scale=struct.unpack_from('<4I',v,8); s.format=v[24:28][::-1].decode(errors='replace').strip('\0'); s.layout,=struct.unpack_from('<H',v,36)
        s.name=v[40:168].split(b'\0')[0].decode(errors='replace'); t,=struct.unpack_from('<I',v,168); s.tags=[]; p=184
        while p<184+t: a,l=struct.unpack_from('<II',v,p); s.tags.append((a,v[p+8:p+8+l])); p+=8+l
        s.data=v[184+t:]; s.facet=car.facets.get(key.get('identifier'),''); s.look=car.appearances.get(key.get('appearance',0),'')
    def packing(s): return struct.unpack_from('<I',s.data,8)[0] if s.data[:4] in(b'MLEC',b'CELM') else None
def dmp2(d,w,h,n):
    """A picture in compression 11: one header, then strips of so many rows, each with its length in front."""
    assert d[:4]==b'dmp2'; kind,_,_,m,W,H=struct.unpack_from('<4B2H',d,4); assert (m,W)==(n,w) and H; out=[]; o=12
    if kind==4: # a palette of BGRA, then one byte a pixel; in mode 3 a plane of alpha stands before that and the palette has none
        c,mode=struct.unpack_from('<HB',d,12); assert mode in(3,4) and n==4; pal=[d[16+4*i:20+4*i] for i in range(c)]; o=16+4*c
    for y in range(0,h,H):
        l,=struct.unpack_from('<I',d,o); b=d[o+4:o+4+l]; R=min(H,h-y); o+=4+l
        if kind!=4: out.append(strip(kind,b,w,R,n)); continue
        b=lzfse.decode(b) if b[:3]==b'bvx' else b; N=w*R; q=bytearray(b''.join([pal[i] for i in b[N if mode==3 else 0:][:N]])); out.append(q)
        if mode==3: q[3::4]=b[:N]
    return b''.join(out)
def strip(kind,s,w,h,n):
    """CoreUI's own packing, compression 11 ("deepmap 2"): returns rows of n = 4 (BGRA) or 2 (grey, alpha) bytes a pixel, colours multiplied with alpha.
    Found by comparing with what macOS draws, not read from CoreUI. Kinds 2 (filtered) and 3 (plain); 4 (palette) is in dmp2."""
    if kind not in(2,3): raise NotImplementedError(f'dmp2 kind {kind}')
    o=lzfse.decode(s) if s[:3]==b'bvx' else s; N=w*h
    if kind==3: return o[:N*n]
    A=o[:N]; F=o[N:N+h]; c=n-1; hi=o[N+h:N+h+c*N]; lo=o[N+h+c*N:N+h+2*c*N]; out=bytearray(N*n); up=[0]*(w*c); clip=lambda x:0 if x<0 else 255 if x>255 else x
    for y in range(h):
        f=F[y]; row=[0]*(w*c); i=y*w*c
        for x in range(w):
            j=x*c
            if f==1:
                a=row[j-c] if x else 0; b=up[j]; k=up[j-c] if x else 0; left=abs(b-k)<=abs(a-k)
            for q in range(c):
                e=hi[i+j+q]<<8|lo[i+j+q]; e=-(e>>1) if e&1 else e>>1; a=row[j+q-c] if x else 0; b=up[j+q]
                row[j+q]=e+(0 if f==0 else (a if left else b) if f==1 else a if f==2 else b if f==3 else (a+b+1)>>1)
            z=(y*w+x)*n
            if c==1: out[z]=clip(row[j])
            else: Y,U,V=row[j:j+3]; t=Y-V; out[z]=clip(t+U); out[z+1]=clip(Y+V); out[z+2]=clip(t-U)
            out[z+n-1]=A[y*w+x]
        up=row
    return bytes(out)
def pixels(r):
    """The picture of a rendition with a payload, as bytes of BGRA, grey and alpha, or RGBA half floats (RGBW), multiplied with alpha."""
    n={'ARGB':4,'GA8':2,'RGBW':8,'GA16':4}[r.format.strip()]; d=r.data; p=r.packing(); assert d[:4]==b'MLEC'; b=d[16:]
    if p==11: k=struct.unpack_from('<4I',b); return dmp2(b[16:16+k[2]],r.w,r.h,n)
    parts=[]
    if b[:4]==b'KCBC':
        o=0
        while b[o:o+4]==b'KCBC': rows,l=struct.unpack_from('<II',b,o+12); parts.append((rows,b[o+20:o+20+l])); o+=20+l
    else: parts=[(r.h,b)]
    out=bytearray()
    for rows,s in parts:
        s=zlib.decompress(s,47) if p==2 else lzfse.decode(s) if s[:3]==b'bvx' else s; q=len(s)//rows
        for y in range(rows): out+=s[y*q:y*q+r.w*n]
    return bytes(out)
def picture(r):
    """(width, height, straight 8-bit RGBA) of a rendition, also of one that is a part of an atlas."""
    link=dict(r.tags).get(1010)
    if r.layout==1003 or (link and not r.data):
        x,y,w,h=struct.unpack_from('<4I',link,8); l,=struct.unpack_from('<I',link,26); a=dict(struct.unpack_from('<HH',link,30+i) for i in range(0,l,4)); k={TAGS.get(t,str(t)):v for t,v in a.items() if t}
        if a.get(0): k['look']=a[0]
        at=next(q for q in r.car.atlases() if all(q.key.get(m,0)==k.get(m,0) for m in q.key)); W,H,p=picture(at); top=H-y-h
        return w,h,b''.join(p[4*((top+j)*W+x):4*((top+j)*W+x+w)] for j in range(h))
    p=getattr(r,'done',None)
    if p is None:
        b=pixels(r); out=bytearray(4*r.w*r.h); f=r.format.strip()
        for i in range(r.w*r.h):
            if f=='ARGB': B,G,R,A=b[4*i:4*i+4]
            elif f=='GA8': R,A=b[2*i:2*i+2]; G=B=R
            else: raise NotImplementedError(f)
            out[4*i:4*i+4]=bytes((min(255,(c*255+A//2)//A) if A else 0) for c in (R,G,B))+bytes((A,))
        p=r.done=bytes(out)
    return r.w,r.h,p
def png(path,w,h,rgba):
    c=lambda t,b:struct.pack('>I',len(b))+t+b+struct.pack('>I',zlib.crc32(t+b))
    open(path,'wb').write(b'\x89PNG\r\n\x1a\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,h,8,6,0,0,0))+c(b'IDAT',zlib.compress(b''.join(b'\0'+rgba[4*w*y:4*w*(y+1)] for y in range(h))))+c(b'IEND',b''))
if __name__=='__main__':
    c=Car(sys.argv[1]); print(c.keys); print(c.appearances); kinds=collections.Counter()
    for r in c.renditions():
        kinds[r.layout,r.format,r.data[:4],r.packing()]+=1
        if len(sys.argv)<3 or sys.argv[2].lower() in (r.name+' '+r.facet).lower(): print({k:v for k,v in r.key.items() if v},f'{r.w}x{r.h}',repr(r.format),r.layout,r.data[:4],r.packing(),len(r.data),r.name,'|',r.facet,'|',r.look)
    for k,n in kinds.most_common(): print(n,k,file=sys.stderr)
