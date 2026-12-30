#!/usr/bin/env python3
"""GATEWAY_SSH='ssh root@GATEWAY' watch.py HOURS: Pico and roof gateway listen for aircraft at the same time. Receive only.
logs/pico.csv     time,MHz,floor,max,<40us,40-90us,90-150us,longer   (10 s each)
logs/flarm.log    packets on 868 MHz
logs/gateway.csv  per 100 blocks of 1090 MHz: time,floor,strongest 64 us mean,blocks with a burst
logs/blocks/      recordings that contain a burst"""
import os,re,shlex,subprocess,sys,threading,time
import numpy as np, serial
D=os.path.dirname(os.path.abspath(__file__)); L=D+'/logs/'; os.makedirs(L+'blocks',exist_ok=True); END=time.time()+float(sys.argv[1])*3600
PORT='/dev/serial/by-id/usb-gerontec_pico868_868-if00'
now=lambda:time.strftime('%F %T')
def add(f,s):
    with open(L+f,'a') as h: h.write(s+'\n')

def pico():
    plan=[1090,1090,1080]; k=0
    while time.time()<END:
        try:
            with serial.Serial(PORT,115200,timeout=1) as s:
                b=b''; add('watch.log',now()+' pico connected'); last=time.time(); wait=0; s.write(b'\n')
                while time.time()<END:
                    b+=s.read(4096)
                    if time.time()-last>90: raise OSError('silent')
                    while b'\n' in b:
                        l,b=b.split(b'\n',1); l=l.decode(errors='replace').strip(); last=time.time()
                        if l.startswith('PK '): add('flarm.log',now()+' '+l)
                        m=re.match(r'count (\d+)\d{6} .*floor (\S+) max (\S+) .*<40us (\d+) 40-90us (\d+) 90-150us (\d+) longer (\d+)',l)
                        if m: add('pico.csv',','.join((now(),)+m.groups())); wait=0
                        # one count after each 8 s round on 868 MHz
                        if l.startswith('alive') and time.time()-wait>40: s.write(b'\ncount %d\n'%plan[k%3]); k+=1; wait=time.time()
        except Exception as e: add('watch.log',now()+' pico: %s'%str(e)[:90]); time.sleep(20)

f=np.fft.fftfreq(4096,1/4); w=np.ones(4096); w[:32]=np.linspace(0,1,32); w[-32:]=w[:32][::-1]
H1=np.clip((.6-abs(f))/.3,0,1)
def gateway():
    while time.time()<END:
        try:
            p=subprocess.Popen(shlex.split(os.environ['GATEWAY_SSH'])+['sh /tmp/iqcap.sh 1090 1400 2>/dev/null'],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
            kill=threading.Timer(420,p.kill); kill.start(); n=0; S=[]
            while True:
                r=p.stdout.read(16388)
                if len(r)<16388: break
                b=np.frombuffer(r[4:],'<i2').astype(float); z=b[1::2]+1j*b[0::2]
                a=abs(np.fft.ifft(np.fft.fft(z*w)*H1))[64:-64]**2; m=np.median(a); c=np.cumsum(a/m); e=(c[256:]-c[:-256]).max()/256
                S.append((m,e)); n+=1
                if e>3.2:
                    add('gateway.log','%s burst %.2f'%(now(),e))
                    if len(os.listdir(L+'blocks'))<3000: open(L+'blocks/%.3f.bin'%time.time(),'wb').write(r)
                if len(S)==100:
                    x=np.array(S); add('gateway.csv','%s,%.1f,%.2f,%d'%(now(),10*np.log10(np.median(x[:,0])),x[:,1].max(),(x[:,1]>3.2).sum())); S=[]
            kill.cancel(); p.wait(timeout=20)
            if n<100: add('watch.log',now()+' gateway gave %d blocks'%n); time.sleep(60)
        except Exception as e: add('watch.log',now()+' gateway: %s'%str(e)[:90]); time.sleep(60)
t=[threading.Thread(target=x) for x in (pico,gateway)]
for x in t: x.start()
for x in t: x.join()
add('watch.log',now()+' end')
