"""usage: icons.py Assets.car NAME OUT.png [SIZE] [dark]      draws a layered macOS icon from its recipe
NAME is the app's CFBundleIconName, ICON the program built from icon.c (environment, else ./icon).  JOB=1 prints the description instead.  CACHE names a directory that keeps unpacked pictures.
The recipe's format and what each number does."""
import sys,os,re,struct,subprocess,tempfile,hashlib
import xml.etree.ElementTree as ET
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import car,lzfse
INSET=100/1024  # relativeInset of IconFoundation's macosIconSpecification, the same for every size
LOOKS={'dark':('NSAppearanceNameDarkAqua','UIAppearanceDark'),'light':('NSAppearanceNameAqua','UIAppearanceLight')}
lin=lambda v:-lin(-v) if v<0 else v/12.92 if v<=.04045 else ((v+.055)/1.055)**2.4
enc=lambda v:-enc(-v) if v<0 else v*12.92 if v<=.0031308 else 1.055*v**(1/2.4)-.055
P3=((.8224621,.177538,0),(.0331941,.9668058,0),(.0170827,.0723974,.9105199))
SRGB=((1.2249402,-.2249402,0),(-.0420570,1.0420570,0),(-.0196376,-.0786361,1.0982737))
srgb=lambda c:tuple(enc(sum(a*lin(b) for a,b in zip(m,c))) for m in SRGB)+(c[3],)  # Display P3 to sRGB, beyond 0..1 where P3 is: what icon.c blends in
def colour(r):
    """A colour rendition as Display P3 with alpha.  Spaces: 1 sRGB, 2 grey gamma 2.2, 3 Display P3, 4 extended sRGB, 5 extended linear sRGB, 6 extended grey; 0x100 adds a system colour's name."""
    cs,n=struct.unpack_from('<II',r.data,8); v=struct.unpack_from('<%dd'%n,r.data,16); cs&=255
    if cs in(2,6): return v[0],v[0],v[0],v[1]  # the number itself, no gamma: RenderBox's RBColorFromCGColor2
    if cs==3: return v
    l=v[:3] if cs==5 else [lin(x) for x in v[:3]]; return tuple(enc(sum(a*b for a,b in zip(m,l))) for m in P3)+(v[3],)
def automatic(c):
    """A gradient made from one colour (IconRendering 0x7ffc18918c80): (first colour, its place, second colour, its place)."""
    L=.2126*c[0]+.7152*c[1]+.0722*c[2]; by,a,b=(.2,0,.7) if L<=.25 else (.25,0,.7) if L<=.5 else (.3,0,.7) if L<=.75 else (-.1,1,.3)
    d=[x+.2*(x-L) for x in c[:3]]; d=tuple(x+by*(x if by<0 else 1-x) for x in d)+(c[3],); return (d,a,c,b) if a<b else (c,b,d,a)
class Icon:
    def __init__(s,path,look):
        s.car=car.Car(path); s.all=list(s.car.renditions()); s.look=look; s.named={}
        for r in s.all: s.named.setdefault(r.facet,[]).append(r)
    def best(s,rs):
        """The rendition for this look, else the one for every look."""
        for l in LOOKS[s.look]+('NSAppearanceNameSystem',''):
            for r in rs:
                if r.look==l and r.key.get('gamut',0)==0: return r
        return rs[0] if rs else None
    def at(s,key):
        k={car.TAGS.get(t,str(t)):v for t,v in (struct.unpack_from('<HH',key,i) for i in range(0,len(key)-3,4)) if t}
        return s.best([r for r in s.all if all(r.key.get(n,0)==k[n] for n in ('element','part','identifier') if n in k)])
    def fill(s,name):
        """(first colour, second colour, x0, y0, x1, y1) of a colour or gradient."""
        r=s.best(s.named.get(name,[]))
        if r is None: raise KeyError(name)
        if r.layout==1009: c=colour(r); return c,c,0,0,0,1
        n,kind=struct.unpack_from('<II',r.data,4); x0,y0,x1,y1=struct.unpack_from('<4f',r.data,16); p=32; cs=[]
        for _ in range(n): at,l=struct.unpack_from('<fI',r.data,p); cs.append((at,colour(s.best(s.named[r.data[p+8:p+8+l].split(b'\0')[0].decode()])))); p+=8+l
        if kind==0: c0,a,c1,b=automatic(cs[0][1]); return c0,c1,x0+a*(x1-x0),y0+a*(y1-y0),x0+b*(x1-x0),y0+b*(y1-y0)
        if len(cs)>2: raise NotImplementedError('gradient with %d colours'%len(cs))
        return cs[0][1],cs[-1][1],x0,y0,x1,y1
def shape(svg):
    """The drawing with every shape plain white, as Apple makes it for a layer with a colour of its own and for the distances (IconRendering 0x7ffc1891af70)."""
    root=ET.fromstring(re.sub(rb'<!DOCTYPE[^\[>]*(\[.*?\]\s*)?>',b'',svg,flags=re.S))
    cut={id(e) for m in root.iter() if str(m.tag).endswith('}mask') for e in m.iter()} # what is cut out stays so
    for e in root.iter():
        if id(e) in cut: continue
        t=str(e.tag).split('}')[-1]; st=dict((a.strip(),b.strip()) for a,b in (x.split(':',1) for x in e.get('style','').split(';') if ':' in x)); own=lambda n:st.get(n,e.get(n))
        if t=='g' and float(own('opacity') or 0)>0: st['opacity']='1'
        elif t in('path','rect','circle','ellipse','line','polyline','polygon'):
            if own('stroke') not in(None,'none'): st.update({'stroke':'#fff','stroke-opacity':'1'})
            st.update({'fill':'#fff','fill-opacity':'1','opacity':'1'})
        else: continue
        e.set('style',';'.join('%s:%s'%x for x in st.items()))
    return ET.tostring(root)
def layers(r):
    """One dict per layer of a stack (1019) or group (1020)."""
    t=dict(r.tags); n,=struct.unpack_from('<I',t[1012]); p=q=8; out=[]; g=t.get(1021)
    for i in range(n):
        _,x,y,w,h,blend,op,l=struct.unpack_from('<5iIfI',t[1012],p); key=t[1012][p+32:p+32+l]; p+=32+l
        bits,blur,m=struct.unpack_from('<IfI',t[1020],q); name=t[1020][q+12:q+12+m].split(b'\0')[0].decode(); q+=12+m
        spec,tr,style,sh,_=struct.unpack_from('<IfIfI',g,8+20*i) if g else (0,0,0,0,0)
        out.append(dict(rect=(x,y,w,h),blend=blend,opacity=op,key=key,light=bits&1,by=bits>>1&1,blur=blur,name=name,specular=spec&1,translucency=tr,style=style,shadow=sh))
    assert p==len(t[1012]) and q==len(t[1020]); return out
def describe(path,name,out,size,look,tmp):
    ic=Icon(path,look); st=ic.best([r for r in ic.named.get(name,[]) if r.layout==1019])
    if st is None: raise SystemExit('%s has no layered icon %s'%(path,name))
    f=lambda *v:' '.join('%g'%x for x in v); top=layers(st); bg=top[0]; b=ic.at(bg['key'])
    if b.layout not in(1009,1021): raise NotImplementedError('background of kind %d'%b.layout)
    c0,c1,_,y0,_,y1=ic.fill(b.facet); white=min(c0[:3]+c1[:3])>=.99
    job=['%s\n%d %g %d %d'%(out,size,INSET,look=='dark',white),'bg '+f(*srgb(c0),*srgb(c1),.1+.8*y0,.1+.8*y1)]; k=0
    for g in top[1:]:
        r=ic.at(g['key']); ls=layers(r); it=[]
        for l in ls:
            s=ic.at(l['key']); base='%s/%d'%(tmp,k); k+=1; x,y,w,h=l['rect']
            if s.format.strip()=='SVG':
                n,=struct.unpack_from('<I',s.data,8); d=s.data[12:12+n]; kind='svg'; d=lzfse.decode(d) if d[:3]==b'bvx' else d; open(base,'wb').write(d); open(base+'.shape','wb').write(shape(d))
            else:
                kind='png'
                if os.environ.get('CACHE'): base='%s/%s.png'%(os.environ['CACHE'],hashlib.sha1(repr((s.w,s.h,s.format)).encode()+s.data).hexdigest())
                if not os.path.exists(base): W,H,p=car.picture(s); car.png('%s.%d'%(base,os.getpid()),W,H,p); os.rename('%s.%d'%(base,os.getpid()),base)
            it.append(' '.join([kind,base,f(x,y,w,h),str(l['blend']),f(l['opacity']),str(l['light']),str(int(bool(l['name'])))]))
            if l['name']: c0,c1,*a=ic.fill(l['name']); it.append(f(*srgb(c0),*srgb(c1),*a))
        job.append(' '.join(['group',f(g['opacity']),str(g['blend']),f(g['blur']),str(g['specular']),f(g['translucency']),str(g['style']),f(g['shadow']),str(g['by']),str(len(ls))])); job+=it
    return '\n'.join(job)+'\nend\n'
if __name__=='__main__':
    a=sys.argv[1:]; look='dark' if 'dark' in a else 'light'; a=[x for x in a if x!='dark']
    with tempfile.TemporaryDirectory() as t:
        j=describe(a[0],a[1],os.path.abspath(a[2]),int(a[3]) if len(a)>3 else 512,look,t)
        if os.environ.get('JOB'): print(j); sys.exit()
        subprocess.run([os.environ.get('ICON',os.path.join(os.path.dirname(os.path.abspath(__file__)),'icon'))],input=j,text=True,check=True)
