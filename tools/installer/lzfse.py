"""Unpacks LZFSE and LZVN streams (bvx2, bvx1, bvxn, bvx-). Only the standard library.

Written after Apple's reference implementation (https://github.com/lzfse/lzfse), whose tables it uses:
Copyright (c) 2015-2016, Apple Inc. All rights reserved. BSD-3-Clause:

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:
1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
3. Neither the name of the copyright holder(s) nor the names of any contributors may be used to endorse or promote products derived from this software without specific prior written permission.
THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED.
IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
A block may refer back to the blocks before it, so all of them write into one buffer.
"""
import struct
LX=(0,)*16+(2,3,5,8); LB=tuple(range(16))+(16,20,28,60)
MX=(0,)*16+(3,5,8,11); MB=tuple(range(16))+(16,24,56,312)
DX=tuple(i//4 for i in range(64)); DB=[0]
for x in DX[:-1]: DB.append(DB[-1]+(1<<x))
BITS=(2,3,2,5,2,3,2,8,2,3,2,5,2,3,2,14)*2; VALS=(0,2,1,4,0,3,1,-1,0,2,1,5,0,3,1,-1,0,2,1,6,0,3,1,-1,0,2,1,7,0,3,1,-1)
def table(freq,n,extra=None,base=None):
    t=[]; top=n.bit_length()-1
    for s,f in enumerate(freq):
        if not f: continue
        k=top-f.bit_length()+1; j0=((2*n)>>k)-f
        for j in range(f):
            q=k if j<j0 else k-1; t.append((q,((f+j)<<q)-n if j<j0 else (j-j0)<<q,s if extra is None else extra[s],None if base is None else base[s]))
    return t
class Bits: # read from the end; bits is 0 to -7, the unused ones of the last byte
    def __init__(s,b,unused): s.v=int.from_bytes(b,'little'); s.n=len(b)*8+unused; s.b=b
    def __call__(s,k):
        if not k: return 0
        s.n-=k; i=s.n>>3; return int.from_bytes(s.b[i:i+5],'little')>>(s.n&7)&((1<<k)-1)
def copy(out,d,m):
    if not 0<d<=len(out): raise ValueError('distance')
    if d>=m: out+=out[len(out)-d:len(out)-d+m]
    else: p=bytes(out[-d:]); out+=(p*(m//d+1))[:m]
def lzvn(s,out):
    p=0; D=0
    while p<len(s):
        c=s[p]
        if c==6: return
        if c in(14,22): p+=1; continue
        L=M=0
        if c==0xE0: L=s[p+1]+16; p+=2
        elif c>>4==14: L=c&15; p+=1
        elif c==0xF0: M=s[p+1]+16; p+=2
        elif c>>4==15: M=c&15; p+=1
        elif c>>5==5: L=c>>3&3; M=((c&7)<<2|s[p+1]&3)+3; D=s[p+1]>>2|s[p+2]<<6; p+=3
        else:
            L=c>>6; M=(c>>3&7)+3
            if c&7==6: p+=1
            elif c&7==7: D=s[p+1]|s[p+2]<<8; p+=3
            else: D=(c&7)<<8|s[p+1]; p+=2
        out+=s[p:p+L]; p+=L
        if M: copy(out,D,M)
def block(out,nl,lp,nm,mp,lb,ls,mb,l,m,d,freq,body):
    T=table(freq[104:360],1024); r=Bits(body[:lp],lb); lit=bytearray()
    a=list(ls)
    for i in range(0,nl,4):
        for j in range(4): q,dl,s,_=T[a[j]]; a[j]=dl+r(q); lit.append(s)
    L=table(freq[:20],64,LX,LB); M=table(freq[20:40],64,MX,MB); D=table(freq[40:104],256,DX,DB); r=Bits(body[lp:lp+mp],mb); p=0; dist=0
    for _ in range(nm):
        q,dl,x,b=L[l]; l=dl+r(q); n=b+r(x)
        q,dl,x,b=M[m]; m=dl+r(q); k=b+r(x)
        q,dl,x,b=D[d]; d=dl+r(q); dist=(b+r(x)) or dist
        out+=lit[p:p+n]; p+=n
        if k: copy(out,dist,k)
def decode(s):
    out=bytearray(); p=0
    while True:
        g=s[p:p+4]
        if g==b'bvx$': return bytes(out)
        n,=struct.unpack_from('<I',s,p+4)
        if g==b'bvx-': out+=s[p+8:p+8+n]; p+=8+n; continue
        if g==b'bvxn': c,=struct.unpack_from('<I',s,p+8); lzvn(s[p+12:p+12+c],out); p+=12+c; continue
        want=len(out)+n
        if g==b'bvx2':
            a,b,c=struct.unpack_from('<3Q',s,p+8); h=c&0xffffffff; F=[]; acc=nb=0; q=p+32
            if h>32:
                for _ in range(360):
                    while nb<14 and q<p+h: acc|=s[q]<<nb; nb+=8; q+=1
                    w=BITS[acc&31]; F.append((acc>>4&15)+8 if w==8 else (acc>>4&1023)+24 if w==14 else VALS[acc&31]); acc>>=w; nb-=w
            else: F=[0]*360
            lp=a>>20&0xfffff; mp=b>>40&0xfffff
            block(out,a&0xfffff,lp,a>>40&0xfffff,mp,(a>>60&7)-7,[b>>10*i&1023 for i in range(4)],(b>>60&7)-7,c>>32&1023,c>>42&1023,c>>52&1023,F,s[p+h:p+h+lp+mp]); p+=h+lp+mp
        elif g==b'bvx1':
            nr,_,nl,nm,lp,mp=struct.unpack_from('<6I',s,p+4); lb,*ls,mb,l,m,d=struct.unpack_from('<i4Hi3H',s,p+28); F=struct.unpack_from('<360H',s,p+50)
            block(out,nl,lp,nm,mp,lb,ls,mb,l,m,d,F,s[p+772:p+772+lp+mp]); p+=772+lp+mp
        else: raise ValueError(f'unknown block {g!r}')
        if len(out)!=want: raise ValueError('wrong length')
