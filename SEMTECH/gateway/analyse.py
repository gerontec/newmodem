"""Noise and pulses in recordings of iqcap: python3 analyse.py FILE..."""
import sys
import numpy as np
f=np.fft.fftfreq(4096,1/4)
for bw in (.45,.6,.8):
  H=np.clip((bw+.15-abs(f))/.3,0,1)
  for fn in sys.argv[1:]:
    r=open(fn,'rb').read(); n=len(r)//16388
    b=np.stack([np.frombuffer(r[i*16388+4:(i+1)*16388],'<i2').astype(float) for i in range(n)]); z=b[:,1::2]+1j*b[:,0::2]
    w=np.ones(4096); w[:32]=np.linspace(0,1,32); w[-32:]=w[:32][::-1]
    a=abs(np.fft.ifft(np.fft.fft(z*w)*H))[:,64:-64]; m=np.median(a); p=(a/m)**2
    c=np.cumsum(p,1); res=[]
    for L in (256,480):   # 64 us, 120 us
        e=(c[:,L:]-c[:,:-L])/L; res.append((round(float(np.median(e)),2),round(float(np.percentile(e.max(1),50)),2),np.round(np.sort(e.max(1))[-5:],2).tolist()))
    print('bw %.2f'%bw,fn.split('/')[-1],'n',n,'floor %.0f'%m,'top amp',np.round(np.sort(a.max(1)/m)[-6:],1).tolist(),'mean power 64us',res[0],'120us',res[1])
