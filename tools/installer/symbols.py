"""Draws SF Symbols from the outlines in the Assets.car of CoreGlyphs.bundle or CoreGlyphsPrivate.bundle. Needs rsvg-convert.

    python3 -I symbols.py FILE.car NAME POINTS small|medium|large SCALE OUT.png [WEIGHT] [VALUE]

WEIGHT is a name from WEIGHTS, regular if not given. VALUE, 0 to 1, is for symbols whose layers light up one after the other.

A symbol has outlines for ultralight (1), regular (4) and black (9) at the small size, and for regular at medium and large, all for 13 points. CoreUI uses one of these
as it is where there is one. For all others it takes the small outline, adds shares of the ways to ultralight and to black, and makes that as large as the size says.
Both are read in its code: the shares in +[CUIVectorGlyphMutator _interpolationData] (7ff80d552c27), the factors in transformForGlyphSize: (7ff80d5552cb).
"""
import sys,os,re,math,struct,subprocess
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import car,lzfse
SIZE={'small':1,'medium':2,'large':3}
NUM=re.compile(r'-?(?:\d+\.\d*|\.\d+|\d+)(?:e-?\d+)?')
def outlines(c):
    """{name: {(weight, size): (svg text, metrics)}}"""
    out={}
    for r in c.renditions():
        if r.layout==1017 and r.key.get('appearance',0)==0 and r.key.get('direction',0) in(0,5) and r.key.get('locale',0)==0: out.setdefault(r.facet,{})[r.key['26'],r.key['27']]=r
    return out
def text(r):
    v,l=struct.unpack_from('<II',r.data,4); s=r.data[12:12+l]; s=lzfse.decode(s) if s[:3]==b'bvx' else s; m=struct.unpack_from('<9f',dict(r.tags)[1018],4); return s.decode(),m
def parts(s,kind='monochrome'):
    """viewBox, matrix, [(layers, path)]. A path may belong to several layers. "!" after a layer: it clears what is behind it, "-": it is not drawn itself"""
    rule={n:('!' if 'clear-behind:true' in b else '')+('-' if re.search(r'(?<![a-z-])opacity:0(\.0*)?;',b) else '') for n,b in re.findall(r'\.'+kind+r'-(\d+)[^{]*\{([^}]*)\}',s)}
    own=lambda k:tuple(n+rule.get(n,'') for n in re.findall(kind+r'-(\d+)',k))
    return [float(x) for x in re.search(r'viewBox="([^"]*)"',s)[1].split()],[float(x) for x in re.search(r'<g[^>]*matrix\(([^)]*)\)',s)[1].split()],[(own(k),d) for k,d in re.findall(r'<path class="([^"]*'+kind+r'-[^"]*)"[^>]*? d="([^"]*)"',s)]
def curves(d):
    """The path as [(command, absolute points)] with only M, C and Z. The files shorten lines and smooth curves differently per weight."""
    out=[];x=y=sx=sy=0;last=None
    for c,rest in re.findall(r'([a-zA-Z])([^a-zA-Z]*)',d.replace('e-','E-') if 'e-' in d else d):
        n=[float(v) for v in NUM.findall(rest)]; C=c.upper(); rel=c!=C
        if C=='Z': out.append(('Z',[])); x,y=sx,sy; last=None; continue
        size={'M':2,'L':2,'H':1,'V':1,'C':6,'S':4}[C]
        for i in range(0,len(n),size):
            q=n[i:i+size]; ox,oy=(x,y) if rel else (0,0)
            if C=='H': q=[q[0]+ox,y]
            elif C=='V': q=[x,q[0]+oy]
            else: q=[v+(oy if j%2 else ox) for j,v in enumerate(q)]
            if C=='S': q=([2*x-last[0],2*y-last[1]] if last else [x,y])+q
            if C=='M' and i==0: out.append(('M',q)); sx,sy=q; last=None
            elif len(q)==2: out.append(('C',[x,y]+q+q)); last=None
            else: out.append(('C',q)); last=q[2:4]
            x,y=q[-2:]
    return out
def between(a,b,o,t): # o + t*(b - a), point by point
    if t==0: return o
    a,b,o=curves(a),curves(b),curves(o); assert [c for c,_ in a]==[c for c,_ in b]==[c for c,_ in o],'outlines do not match'
    return ''.join(c+' '.join('%.3f'%(r+t*(q-p)) for p,q,r in zip(x,y,z)) for (c,x),(_,y),(_,z) in zip(a,b,o))
WEIGHTS={'ultralight':1,'thin':2,'light':3,'regular':4,'medium':5,'semibold':6,'bold':7,'heavy':8,'black':9}
FACTOR={1:1,2:1.276,3:1.647}
SHARES={1:((1,0),(.7741935483870966,0),(.3333333333333333,0),(0,0),(0,.18),(0,.318),(0,.5),(0,.7639789473684211),(0,1)), # (to ultralight, to black) for each weight
    2:((1.0680143742402992,0),(.8679677704534828,0),(.47740059163160353,0),(.18209370032725572,0),(.14843750853532175,.1649529780564263),(.12263442816150573,.2914169278996865),
       (.08860427868299477,.45820271682340646),(.039241864054824986,.7001337513061651),(-.004885142961266188,.9164054336468129)),
    3:((1.1353465978260868,0),(.9624792734922861,0),(.624976402173913,0),(.3697913043478261,0),(.30034952162225337,.13072859799999997),(.24711082153264766,.2309538564666666),
       (.1768974634434575,.36313499444444436),(.07504951544595084,.5548702715111109),(.01599637746091113,.7262699888888887))}
def between(u,o,b,s,t): # point by point
    u,o,b=curves(u),curves(o),curves(b); assert [c for c,_ in u]==[c for c,_ in o]==[c for c,_ in b],'outlines do not match'
    return ''.join(c+' '.join('%.3f'%(r+s*(p-r)+t*(q-r)) for p,r,q in zip(x,y,z)) for (c,x),(_,y),(_,z) in zip(u,o,b))
def levels(set_): return struct.unpack_from('<I',dict(set_[4,1].tags)[1019],4)[0]==3 # this symbol wants them by itself
def blend(set_,weight='regular',size=1,kind='monochrome'):
    """(viewBox, matrix, [(layers, path)], margins left, top, right, bottom, the baseline from the top) for 13 points"""
    w=WEIGHTS[weight]; margins=lambda r:list(text(r)[1][4:8])
    if (w,size) in set_: r=set_[w,size]; p=parts(text(r)[0],kind); return *p,margins(r),p[1][5]
    u,o,b=(set_[k,1] for k in(1,4,9)); s,t=SHARES[size][w-1]; f=FACTOR[size]; mix=lambda x,y,z:[f*(q+s*(p-q)+t*(r-q)) for p,q,r in zip(x,y,z)]
    pu,po,pb=(parts(text(r)[0],kind) for r in(u,o,b))
    return mix(pu[0],po[0],pb[0]),mix(pu[1],po[1],pb[1]),[(k,between(x,y,z,s,t)) for (_,x),(k,y),(_,z) in zip(pu[2],po[2],pb[2])],mix(*map(margins,(u,o,b))),mix(pu[1],po[1],pb[1])[5]-13*.352294921875*(f-1) # half the height of capitals stays where it is
half=lambda v:int(v+.5)
def box(g,points):
    """(width, height, x, y) of the picture in whole points as AppKit makes it (_getMetricsFromVectorGlyph, -[CUINamedVectorGlyph contentBounds]), and where the outline goes.
    There it is stretched into whole pixels of the screen; here it keeps its shape, in the middle of that place."""
    k=points/13; w,h=g[0][2]*k,g[0][3]*k; l,t,r,b=(half(v*k) for v in g[3]); W,H=math.ceil(w-1e-6),math.ceil(h-1e-6)
    return W+l+r,H+t+b,l+(W-w)/2,t+(H-h)/2
def classes(r,kind):
    """What the style sheet says for each layer of a way to draw (monochrome, hierarchical): (from which value on it is lit, primary, secondary or tertiary)"""
    s=text(r)[0]; at={n:float(v) for n,v in re.findall(r'\.'+kind+r'-(\d+)[^{]*\{[^}]*variable-threshold:([\d.]+)',s)}; level=dict(re.findall(kind+r'-(\d+):(\w+)',s))
    return at,level
OFF=.3 # what is left of a layer that is not lit (7ff80d611130)
TERTIARY=65/216 # of the label colours: 0.2549 and 0.8470
LEVEL={'primary':1,'secondary':.5,'tertiary':.25} # one colour, for symbols that want levels by themselves (rendering mode 3); tertiary seen in the export of `display`, secondary NOT READ
def svg(g,scale,w,h,dx=0,dy=0,sx=1,sy=1,value=None,set_=None,two=False):
    """All paths of a layer are one shape. A clearing layer is black in a mask over the layers before it. With `value` the layers are lit from their threshold on; `two`: primary and tertiary"""
    v,m,p=g[:3]; at=f'transform="translate({dx} {dy}) scale({scale*sx} {scale*sy}) matrix({" ".join(map(str,m))})"'; L={}
    own=set_ and levels(set_)
    from_,_=classes(set_[4,1],'hierarchical' if own or two else 'monochrome') if set_ else ({},{}); level=classes(set_[4,1],'hierarchical')[1] if set_ else {}
    for ks,d in p:
        for k in ks: L.setdefault(k,[]).append('M0 0'+d) # a path's first point is absolute, also when paths are joined
    body='';masks=''
    for n,k in enumerate(sorted(L,key=lambda k:int(k.strip('!-')))):
        i=k.strip('!-'); shade=(1 if value is None or value>from_.get(i,-1) else OFF)*((TERTIARY if level.get(i,'primary')!='primary' else 1) if two else LEVEL[level.get(i,'primary')] if own else 1)
        shape=f'<path {at} d="{" ".join(L[k])}"/>'
        if '!' in k: masks+=f'<mask id="m{n}" maskUnits="userSpaceOnUse" x="0" y="0" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="#fff"/><g fill="#000">{shape}</g></mask>'; body=f'<g mask="url(#m{n})">{body}</g>'
        if '-' not in k: body+=shape if shade==1 else f'<g opacity="{shade}">{shape}</g>'
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><defs>{masks}</defs><g fill="#fff">{body}</g></svg>'
def draw(s,out): subprocess.run(['rsvg-convert','-o',out],input=s.encode(),check=True)
if __name__=='__main__':
    f,name,pt,size,scale,out=sys.argv[1:7]; g=blend(outlines(car.Car(f))[name],sys.argv[7] if len(sys.argv)>7 else 'regular',SIZE[size]); k=float(scale); W,H,x,y=box(g,float(pt))
    draw(svg(g,k*float(pt)/13,round(W*k),round(H*k),x*k,y*k),out)
