"""Draws tuning.png from data/. Run it in this directory; needs numpy and matplotlib."""
import numpy as np, matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
from matplotlib.colors import LinearSegmentedColormap as L
def load(p):
    R={}
    for l in open(p):
        q=l.split()
        if len(q)==3 and len(q[2])==256: R[int(q[1])]=-np.frombuffer(bytes.fromhex(q[2]),np.uint8).astype(float)/2
    k=sorted(R); return np.array(k),np.array([R[i] for i in k])
cm=L.from_list('b',['#f4f8fd','#cde2fb','#86b6ef','#2a78d6','#184f95','#0d366b'])
plt.rcParams.update({'font.family':'DejaVu Sans','font.size':9,'axes.edgecolor':'#c3c2b7','text.color':'#0b0b0b','axes.labelcolor':'#52514e','xtick.color':'#52514e','ytick.color':'#52514e'})
fig,ax=plt.subplots(1,2,figsize=(8.2,3.9),layout='constrained')
for a,f,e,t,txt in ((ax[0],'1835-1860',1844.45,'Lower end, divider 5/6 on','stuck at 1844.4 MHz'),(ax[1],'2785-2820',2812.9,'Upper end, divider off','stuck at 2813 MHz')):
    k,X=load('data/'+f+'.txt'); X=X-np.median(X,1,keepdims=True)
    im=a.imshow(X,origin='lower',aspect='auto',cmap=cm,vmin=0,vmax=8,extent=[-8,8,k[0]-.5,k[-1]+.5],interpolation='nearest')
    a.axhline(e,color='#0b0b0b',lw=1,ls='--'); a.set_title(t,loc='left',fontsize=10,fontweight='bold')
    a.text(-1,e+(-.3 if f=='1835-1860' else .3),txt,ha='right',va='top' if f=='1835-1860' else 'bottom',fontsize=8.5,bbox=dict(fc='white',ec='none',pad=1.5,alpha=.9))
    a.set_ylim(e-12,e+7.5) if f=='2785-2820' else a.set_ylim(e-9.4,e+10); a.set_xlabel('Offset from the tuned frequency (MHz)'); a.set_ylabel('Tuned to (MHz)')
c=fig.colorbar(im,ax=ax,shrink=.85); c.set_label('dB above the median of the row'); c.outline.set_visible(False)
fig.savefig('tuning.png',dpi=170,facecolor='white')
