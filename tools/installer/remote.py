"""A file on a web server that can be read in pieces, for hfs.py and payload.py: only what is asked for is fetched, in blocks.

    REMOTE_BLOCK=N   size of a block, 256 KB if not given
"""
import http.client, os, time, urllib.error, urllib.request
class Remote:
    def __init__(s,url):
        s.url,s.pos,s.kept,s.got,s.asked,s.block=url,0,{},0,0,int(os.environ.get('REMOTE_BLOCK',262144)); s.fetch(0,1)
    def fetch(s,a,n,told=None):
        """n bytes from a on. A connection that breaks off is taken up where it stopped, five times in a row without anything new at most"""
        d=b''; tries=0
        while True:
            before=len(d)
            try:
                for piece in s.pieces(a+len(d),n-len(d)): d+=piece; told and told(len(piece))
                if len(d)>=min(n,s.size-a): return d
            except urllib.error.HTTPError as e:
                if e.code in (403,404,410): raise OSError('the server has no such file any more') from None
                wrong=e
            except (OSError,http.client.HTTPException) as e:
                if 'whole file' in str(e): raise
                wrong=e
            else: wrong='the answer was too short'
            tries=1 if len(d)>before else tries+1
            if tries>5: raise OSError(f'no connection to the server: {wrong}')
            time.sleep(tries)
    def pieces(s,a,n):
        q=urllib.request.Request(s.url,headers={'Range':'bytes=%d-%d'%(a,a+n-1),'User-Agent':'installer-reader'})
        with urllib.request.urlopen(q,timeout=60) as r:
            if r.status!=206: raise OSError('the server sends only the whole file') # never read on: it has 18 GB
            s.size=int(r.headers['Content-Range'].rsplit('/',1)[1]); s.asked+=1
            while n>0 and (d:=r.read(min(n,1<<20))): s.got+=len(d); n-=len(d); yield d
    def seek(s,to): s.pos=to
    def tell(s): return s.pos
    def read(s,n):
        n=max(0,min(n,s.size-s.pos)); a=s.pos; first,last=a//s.block,(a+n-1)//s.block
        if n==0: return b''
        s.pos+=n; need=[i for i in range(first,last+1) if i not in s.kept]
        if need: # one request for the whole gap
            o=need[0]*s.block; d=s.fetch(o,min((need[-1]+1)*s.block,s.size)-o)
            for i in range(need[0],need[-1]+1): s.kept[i]=d[(i-need[0])*s.block:(i-need[0]+1)*s.block]
        return b''.join(s.kept[i] for i in range(first,last+1))[a-first*s.block:][:n]
def file(name): return Remote(name) if name.startswith('https://') else open(name,'rb')
