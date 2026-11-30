M=0xFFFFFFFF
def mulhilo(a,b):
    p=a*b; return (p>>32)&M, p&M
def philox(ctr,key,R=10):
    c=list(ctr); k=list(key)
    for r in range(R):
        if r>0:
            k=[(k[0]+0x9E3779B9)&M,(k[1]+0xBB67AE85)&M]
        hi0,lo0=mulhilo(0xD2511F53,c[0]); hi1,lo1=mulhilo(0xCD9E8D57,c[2])
        c=[hi1^c[1]^k[0], lo1, hi0^c[3]^k[1], lo0]
    return c
h=lambda v:'('+', '.join('0x%08x'%x for x in v)+')'
print('zero', h(philox([0]*4,[0,0])))
print('ones', h(philox([M]*4,[M,M])))
print('pi  ', h(philox([0x243f6a88,0x85a308d3,0x13198a2e,0x03707344],[0xa4093822,0x299f31d0])))
def block(run_seed,ns,world,ep,fork,stream,entity,tick,comp):
    k=philox([world,ep,ns,fork],[run_seed&M,run_seed>>32])
    s=philox([stream,entity,k[2],k[3]],[k[0],k[1]])
    return philox([tick&M,tick>>32,comp,0],[s[0],s[1]])
rows=[(0,0,0,0,0,1,0,0,0),(1,0,1337,0,0,1,0,0,0),(1,0,1337,0,0,2,0,0,0),(1,0,1337,0,0,1,7,1500,2),
      (0x0123456789ABCDEF,1,2**32-1,3,5,17,0xDEADBEEF,2**64-1,3)]
for r in rows: print(r, h(block(*r)))
b=block(*rows[0]); print('u_f32', (b[0]>>8), hex(b[0]>>8), (b[0]>>8)*2**-24)
