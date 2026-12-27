#!/usr/bin/env python3
"""Simulates the 3.7 V supply of the modem (U5, TPS565208) with ngspice. Needs ngspice, numpy, matplotlib.
Usage: supply.py   (NGSPICE=/path/to/ngspice if it is not in the PATH)
The control loop of the chip is not published in detail. The ramp here is an assumption, chosen so that the
output capacitors which the datasheet recommends are stable. Values marked in net() without a source are estimates."""
import subprocess,os,sys,numpy as np
from concurrent.futures import ThreadPoolExecutor
import tempfile
W=tempfile.mkdtemp(); NG=os.environ.get('NGSPICE','ngspice')
# assumed control models: injected ramp gain gam (relative to divider), tau1, tau2 [s]; see calib()
def poles(LC,Cre,gam,t1,t2):
    # (1+s Cre)(1+s t1)(1+s t2) + gam s t2 (1+s Cre+s^2 LC) = 0
    a=np.polymul(np.polymul([Cre,1],[t1,1]),[t2,1]); b=np.polymul([gam*t2,0],[LC,Cre,1]); return np.roots(np.polyadd(a,b))
def zeta(p): return min((-x.real/abs(x)) for x in p)
def net(name,ctl,esr=.025,poly=2,cer=2*14e-6,vs=5.0,rcab=.12,rptc=.015,i0=.1,i1=2.5,tstop=6e-3,extra=.4,L=2.2e-6,burst=False):
    g,t1,t2=ctl; o=f'{W}/{name}.dat'
    load=f'PULSE({i0} {i1} 2.5m 2u 2u {burst if burst else "1.5m 10"})'
    bulk=f'Cb nb 0 {220e-6*poly} ic=0\nRb a nb {esr/poly}\nLb0 a a2 1n\nRb0 a2 0 1meg' if poly else ''
    return o,f'''buck {name}
Vs src 0 PWL(0 0 50u {vs})
Rcab src c1 {rcab}
Lcab c1 c2 0.5u ic=0
Rptc c2 c3 {rptc+.007}
Rtr c3 vin 0.018
C12 c3 e12 14u ic=0
Re12 e12 0 5m
C17 vin e17 12u ic=0
Re17 e17 0 4m
Iext c3 0 PWL(0 0 1m 0 1.1m {extra})
Bqs qs 0 V = v(q)>0.5 ? (v(ton)>v(vtt) ? 0 : 1) : ((v(fbx)<v(ref) && v(toff)>0.236 && i(Vl)<6.7 && v(en)>0.5) ? 1 : 0)
Rq qs q 100
Cq q 0 50p ic=0
Ben en 0 V = time>0.2m ? 1 : 0
* on-time ~ Vout/(Vin*550 kHz), in us
Bvtt vtt 0 V = max(0.08, v(a)/max(v(vin),2)/0.55)
Bton 0 ton I = v(q)>0.5 ? 1m : 0
Cton ton 0 1n ic=0
Bdon ton 0 I = v(q)>0.5 ? 0 : v(ton)*0.1
Btof 0 toff I = v(q)<0.5 ? (v(toff)<2 ? 1m : 0) : 0
Ctof toff 0 1n ic=0
Bdof toff 0 I = v(q)<0.5 ? 0 : v(toff)*0.1
Bref ref 0 V = 0.76*min(1,max(0,(time-0.2m)/1m))
Shi vin sw q 0 sh
Slo sw 0 nq 0 sl
Bnq nq 0 V = v(en)>0.5 ? 1-v(q) : 0
.model sh sw(vt=0.5 vh=0.1 ron=0.031 roff=1meg)
.model sl sw(vt=0.5 vh=0.1 ron=0.016 roff=1meg)
Dlo 0 sw dd
.model dd d(is=1e-9 rs=0.02)
Vl sw l1 0
L1 l1 l2 {L} ic=0
Rl l2 a 0.013
Cc a ec {cer} ic=0
Rc ec 0 2m
{bulk}
R21 a fb 38.3k
R22 fb 0 10k
Cf fb 0 5p
* D-CAP2 style ramp, made from the switch node
Bi1 0 v1 I = (v(sw)-v(v1))/{t1*1e9:.6g}
C1 v1 0 {1e-9} ic=0
Bi2 0 v2 I = (v(v1)-v(v2))/{t2*1e9:.6g}
C2 v2 0 {1e-9} ic=0
Bfx fbx 0 V = v(fb) + {g*10/48.3:.6g}*(v(v1)-v(v2))
Rv a mv 0.017
Lv mv mod 20n
Cm mod em 20u ic=0
Rm em 0 5m
Bload mod 0 I = v(stp)*min(1,max(0,v(mod)/2))
Vst stp 0 {load}
.options method=gear reltol=2e-3 abstol=1u vntol=10u chgtol=1e-12
.tran 50n {tstop} 0 50n uic
.control
set wr_singlescale
set filetype=ascii
run
wrdata {o} v(mod) v(a) v(vin) i(Vl) v(sw) i(Lcab)
quit
.endc
.end
'''
def run(name,**k):
    o,t=net(name,**k); f=f'{W}/{name}.cir'; open(f,'w').write(t)
    if os.path.exists(o): os.remove(o)
    r=subprocess.run([NG,'-b',f],capture_output=True,text=True)
    if not os.path.exists(o): return name,None,(r.stdout+r.stderr)[-600:]
    return name,np.loadtxt(o),''
def ana(d,burst=False):
    t,vm,va,vi,il,sw,ic=d.T; ts=lambda a,b:(t>a)&(t<b)
    A=ts(2.1e-3,2.45e-3); B=ts(3.4e-3,3.95e-3); S=ts(2.5e-3,3.4e-3); R=ts(4.0e-3,6e-3)
    e=lambda s:np.diff((d[s,5]>2).astype(int)); f=(e(B)>0).sum()/.55e-3/1e3
    return dict(end=round(t[-1]*1e3,2),v_light=round(np.mean(vm[A]),3),ripA=round(np.ptp(vm[A])*1e3),v_load=round(np.mean(vm[B]),3),ripB=round(np.ptp(vm[B])*1e3),ringA=round(np.ptp(np.convolve(va[B],np.ones(200)/200,'valid'))*1e3,1),vmin=round(vm[S].min(),3),vmax=round(vm[R].max(),3),peak_start=round(vm[ts(0,2.4e-3)].max(),3),ILpk=round(il.max(),2),Iin=round(ic[B].mean(),2),vin_avg=round(vi[B].mean(),3),vin_min=round(vi[S].min(),3),fkHz=round(f))

HERE=os.path.dirname(os.path.abspath(__file__)); MID=(.2,10e-6,30e-6); WEAK=(.2,10e-6,10e-6)
CASES=[('board as designed',dict(ctl=MID)),
 ('polymer capacitors 6 mohm, weak control',dict(ctl=WEAK,esr=.006)),
 ('polymer capacitors 45 mohm, weak control',dict(ctl=WEAK,esr=.045)),
 ('only the ceramic capacitors C20, C21',dict(ctl=MID,poly=0)),
 ('5.0 V, long cable, worst fuse',dict(ctl=MID,rcab=.25,rptc=.025)),
 ('4.75 V, long cable, worst fuse',dict(ctl=MID,vs=4.75,rcab=.25,rptc=.025)),
 ('load on and off at 5 kHz, weak control',dict(ctl=WEAK,esr=.006,burst='0.1m 0.2m')),
 ('load step to 4 A',dict(ctl=MID,i1=4.0))]
if __name__=='__main__':
    import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
    with ThreadPoolExecutor(4) as ex: R=list(ex.map(lambda k:run(f'c{k[0]}',**k[1][1]),enumerate(CASES)))
    print('| Case | Modem lowest | Modem highest | U5 input lowest |\n| --- | --- | --- | --- |')
    for (n,_),(_,d,e) in zip(CASES,R):
        assert d is not None,e
        s=d[:,0]>2.4e-3; print(f'| {n} | {d[s,1].min():.2f} V | {d[s,1].max():.2f} V | {d[s,3].min():.2f} V |')
    fig,ax=plt.subplots(figsize=(8,4.2)); k=10
    for i,c in ((0,'#1f5fbf'),(3,'#c77700'),(5,'#a01c1c')):
        d=R[i][1]; ax.plot(d[::k,0]*1e3,d[::k,1],color=c,lw=1.5,label=CASES[i][0])
    ax.axhline(3.135,color='k',ls='--',lw=1); ax.text(.05,3.15,'lowest voltage the modem allows, 3.135 V',fontsize=8)
    ax.axvspan(2.5,4,color='#888',alpha=.15,lw=0); ax.text(3.25,3.93,'modem draws 2.5 A',ha='center',fontsize=8)
    ax.set(ylim=(2.8,4),xlim=(0,6),xlabel='time in ms',ylabel='voltage at the modem in V'); ax.legend(loc='lower right',fontsize=8,frameon=False)
    for s in ('top','right'): ax.spines[s].set_visible(False)
    fig.tight_layout(); fig.savefig(HERE+'/supply.png',dpi=160)
