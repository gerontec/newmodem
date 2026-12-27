#!/usr/bin/env python3
"""Places the parts and nets of the board. Usage: build.py OUT.kicad_pcb"""
import sys, os, csv, pcbnew
from pcbnew import VECTOR2I, FromMM as mm
HERE=os.path.dirname(os.path.abspath(__file__)); LIB='/usr/share/kicad/footprints/'
W,H=72,62
b=pcbnew.BOARD(); b.SetCopperLayerCount(4)
F,B,G1,P2=pcbnew.F_Cu,pcbnew.B_Cu,pcbnew.In1_Cu,pcbnew.In2_Cu
b.SetLayerType(G1,pcbnew.LT_POWER); b.SetLayerType(P2,pcbnew.LT_POWER)
b.SetLayerName(G1,'GND'); b.SetLayerName(P2,'3V3')
P=lambda x,y:VECTOR2I(mm(x),mm(y))
ds=b.GetDesignSettings(); ds.m_TrackMinWidth=mm(.15); ds.m_MinClearance=mm(.13); ds.m_ViasMinSize=mm(.5); ds.m_MinThroughDrill=mm(.3); ds.m_CopperEdgeClearance=mm(.3)
nc=ds.m_NetSettings.GetDefaultNetclass()
nc.SetClearance(mm(.15)); nc.SetTrackWidth(mm(.2)); nc.SetViaDiameter(mm(.6)); nc.SetViaDrill(mm(.3))
nets={}
def net(n):
    if n not in nets:
        i=pcbnew.NETINFO_ITEM(b,n); b.Add(i); nets[n]=i
    return nets[n]
net('GND')
parts=[]
R4,C4='Resistor_SMD:R_0402_1005Metric','Capacitor_SMD:C_0402_1005Metric'
C8='Capacitor_SMD:C_0805_2012Metric'
def add(ref,val,fp,x,y,rot,pins,mpn='',dnp=False,ref_at=None,note=''):
    l,n=fp.split(':'); f=pcbnew.FootprintLoad(HERE+'/lib.pretty' if l=='lib' else LIB+l+'.pretty',n)
    f.SetFPID(pcbnew.LIB_ID(l,n)); f.SetReference(ref); f.SetValue(val); b.Add(f); f.SetPosition(P(x,y)); f.SetOrientationDegrees(rot)
    for p in f.Pads():
        k=p.GetNumber()
        if k in pins and pins[k]: p.SetNet(net(pins[k]))
    miss=set(pins)-{p.GetNumber() for p in f.Pads()}; assert not miss,(ref,miss)
    f.SetDNP(dnp)
    r=f.Reference(); r.SetTextSize(P(.7,.7)); r.SetTextThickness(mm(.12)); r.SetKeepUpright(True)
    if ref_at: r.SetPosition(P(*ref_at))
    if fp in (R4,C4,C8): r.SetLayer(pcbnew.F_Fab)
    parts.append((ref,val,fp,mpn,dnp,note)); return f
two=lambda a,c:{'1':a,'2':c}
# --- module ---
mod={str(k):'GND' for k in [1,2,26,47,48,*range(72,91),*range(92,100)]}
mod.update({'3':'3V3','4':'3V3','5':'EN'})
for p,io in zip(range(6,19),[2,3,0,1,4,5,6,7,8,9,10,11,12]): mod[str(p)]=f'IO{io}'
mod.update({'19':'SIM_IO','20':'SIM_RST','21':'SIM_CLK_M','22':'SIM_CD','23':'ESIM_IO','24':'ESIM_RST','25':'ESIM_CLK_M',
 '27':'SD_D0','28':'SD_D1','29':'SD_D2','30':'SD_D3','31':'SD_CLK','32':'SD_CMD','42':'USB_DN_M','43':'USB_DP_M','44':'SD_CD','46':'IO37',
 '49':'IO38','50':'IO39','51':'LED','68':'TX0','69':'RX0','70':'IO60','71':'BOOT'})
for p,io in zip(range(52,68),range(42,58)): mod[str(p)]=f'IO{io}'
add('U1','ESP32-S31-WROOM-3U-N16R16V','lib:ESP32-S31-WROOM-3U',38,18,0,mod,'ESP32-S31-WROOM-3U-N16R16V',ref_at=(38,20.5),note='U.FL antenna version; check order code')
add('C1','22uF',C8,23.8,8.0,180,two('3V3','GND'),note='10 V X5R')
add('C2','100nF',C4,24.7,10.1,180,two('3V3','GND'))
add('R1','10k',R4,24.7,11.4,180,two('EN','3V3'))
add('C3','1uF',C4,24.7,12.6,180,two('EN','GND'))
add('R2','10k',R4,50.7,8.4,90,two('BOOT','3V3'))
add('R3','10k',R4,47.6,33,90,two('3V3','IO37'))
# --- antenna ---
add('J1','SMA 5G/LTE antenna','Connector_Coaxial:SMA_Samtec_SMA-J-P-H-ST-EM1_EdgeMount',12,2.1,90,{'1':'RF_ANT','2':'GND'},'SMA-J-P-H-ST-EM1',ref_at=(17.2,2.5))
add('C4','DNP',C4,12.48,5.25,0,two('RF_ANT','GND'),dnp=True,note='matching')
add('R4','0R',R4,12,6.7,90,two('RF_UFL','RF_ANT'),note='matching, series')
add('C5','DNP',C4,12.48,8.2,0,two('RF_UFL','GND'),dnp=True,note='matching')
add('J2','U.FL','Connector_Coaxial:U.FL_Hirose_U.FL-R-SMT-1_Vertical',12,11.4,-90,{'1':'RF_UFL','2':'GND'},'U.FL-R-SMT-1(10)',ref_at=(12,14.4),note='pigtail U.FL-U.FL, 30-50 mm, to U1')
# --- eSIM MFF2 ---
add('U2','eSIM MFF2','Package_DFN_QFN:DFN-8-1EP_6x5mm_P1.27mm_EP4x4mm',18.5,27.5,0,{'1':'GND','3':'ESIM_IO','6':'ESIM_CLK','7':'ESIM_RST','8':'VSIM'},'eUICC in MFF2 (DFN-8 6x5)',ref_at=(18.5,31.2),note='exposed pad not connected')
add('C6','100nF',C4,22.6,23.6,0,two('VSIM','GND'))
add('C7','1uF',C4,20,23.6,180,two('VSIM','GND'))
add('R5','10k',R4,13.4,28.1,180,two('ESIM_IO','VSIM'))
add('R6','22R',R4,24.0,28.14,180,two('ESIM_CLK_M','ESIM_CLK'))
# SIM cards take 3.30 V at most, so they get their own 3.0 V
add('U4','XC6206P302MR','Package_TO_SOT_SMD:SOT-23',12.6,20.6,0,{'1':'GND','2':'VSIM','3':'+5V'},'XC6206P302MR-G',ref_at=(12.6,18.4),note='3.0 V for both SIMs')
add('C15','1uF',C4,16.0,20.6,90,two('+5V','GND'))
add('C16','1uF',C4,12.6,23.2,0,two('VSIM','GND'))
# --- nano SIM ---
add('J3','nano SIM','Connector_Card:nanoSIM_Hinged_CUI_NSIM-2-C',14.2,54.2,0,{'1':'VSIM','2':'SIM_RST','3':'SIM_CLK','5':'GND','7':'SIM_IO','CD':'SIM_CD','SH':'GND'},'NSIM-2-C',ref_at=(14.2,55.5))
add('D1','SMF05C','Package_TO_SOT_SMD:SOT-363_SC-70-6',14.2,42.8,90,{'1':'SIM_CLK','2':'GND','3':'SIM_IO','4':'SIM_RST','5':'SIM_CD','6':'VSIM'},'SMF05C',ref_at=(17,42.8))
add('C8','100nF',C4,10,44.6,0,two('VSIM','GND'))
add('C9','1uF',C4,10,43.2,0,two('VSIM','GND'))
add('R7','10k',R4,20.2,44.6,0,two('SIM_IO','VSIM'))
add('R8','22R',R4,24.4,33.5,90,two('SIM_CLK','SIM_CLK_M'))
add('R9','10k',R4,20.2,43.2,0,two('SIM_CD','3V3'))
# --- microSD ---
add('J4','microSD','Connector_Card:microSD_HC_Hirose_DM3AT-SF-PEJM5',34,53.1,0,{'1':'SD_D2','2':'SD_D3','3':'SD_CMD','4':'3V3','5':'SD_CLK','6':'GND','7':'SD_D0','8':'SD_D1','9':'GND','10':'SD_CD','SH':'GND'},'DM3AT-SF-PEJM5',ref_at=(34,54))
for i,(r,n) in enumerate([('R10','SD_D1'),('R11','SD_D0'),('R12','SD_CMD'),('R13','SD_D3'),('R14','SD_D2')]):
    add(r,'10k',R4,[28.4,29.8,34.8,36.2,37.6][i],40.6,90,two(n,'3V3'))
add('R15','10k',R4,24.2,53,90,two('SD_CD','3V3'))
add('C10','100nF',C4,32.4,42.6,0,two('3V3','GND'))
add('C11','10uF',C8,32.2,40.6,0,two('3V3','GND'),note='10 V X5R')
# --- USB and power ---
add('J5','USB-C','Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12',54,58.65,0,{**{k:'GND' for k in ('A1','A12','B1','B12','SH')},**{k:'VBUS' for k in ('A4','A9','B4','B9')},'A5':'CC1','B5':'CC2','A6':'USB_DP','B6':'USB_DP','A7':'USB_DN','B7':'USB_DN'},'TYPE-C-31-M-12',ref_at=(54,58))
add('D2','USBLC6-2SC6','Package_TO_SOT_SMD:SOT-23-6',53.8,48.6,90,{'1':'USB_DN','6':'USB_DN','3':'USB_DP','4':'USB_DP','2':'GND','5':'VBUS'},'USBLC6-2SC6',ref_at=(53.8,45.9))
add('R16','5.1k',R4,49.2,51.4,90,two('CC1','GND'))
add('R17','5.1k',R4,57.4,51.4,90,two('CC2','GND'))
add('R18','0R',R4,43.6,33,90,two('USB_DN','USB_DN_M'))
add('R19','0R',R4,45.0,33,90,two('USB_DP','USB_DP_M'))
add('F1','1A','Fuse:Fuse_1206_3216Metric',63,57.6,180,two('+5V','VBUS'),'nSMD100 or similar',ref_at=(63,59.6),note='resettable fuse, 1 A hold')
add('U3','AMS1117-3.3','Package_TO_SOT_SMD:SOT-223-3_TabPin2',64,50,90,{'1':'GND','2':'3V3','3':'+5V'},'AMS1117-3.3',ref_at=(64,50))
add('C12','22uF',C8,69.4,52.5,90,two('+5V','GND'),note='10 V X5R')
add('C13','22uF',C8,58.2,44.2,180,two('3V3','GND'),note='10 V X5R')
add('C14','100nF',C4,58.2,46.2,180,two('3V3','GND'))
# --- buttons, LED ---
SW='Button_Switch_SMD:Panasonic_EVQPUJ_EVQPUA'
add('SW1','BOOT',SW,56.5,5,0,two('BOOT','GND'),'EVQPUJ02K',ref_at=(56.5,8))
add('SW2','RESET',SW,56.5,12.4,0,two('EN','GND'),'EVQPUJ02K',ref_at=(56.5,15.4))
add('D3','green','LED_SMD:LED_0603_1608Metric',56.5,19,0,two('GND','LED_A'),'0603 green',ref_at=(56.5,17.6))
add('R20','1k',R4,56.5,20.8,0,two('LED','LED_A'))
# --- headers ---
L=['+5V','GND','3V3']+[f'IO{i}' for i in [2,3,0,1,4,5,6,7,8,9,10,11,12]]+['GND']
add('J6','1x17','Connector_PinHeader_2.54mm:PinHeader_1x17_P2.54mm_Vertical',3.4,8.5,0,{str(i+1):n for i,n in enumerate(L)},'2.54 mm header',ref_at=(3.4,6.2))
RH=['3V3','+5V','GND','IO60','RX0','TX0']+[f'IO{i}' for i in range(57,41,-1)]+['IO39','IO38','GND','GND']
add('J7','2x13','Connector_PinHeader_2.54mm:PinHeader_2x13_P2.54mm_Vertical',65.6,8.5,0,{str(i+1):n for i,n in enumerate(RH)},'2.54 mm header',ref_at=(66.9,6.2))
for i,(x,y) in enumerate([(3,3),(W-3,3),(W-3,H-3),(3,H-3)]):
    f=pcbnew.FootprintLoad(LIB+'MountingHole.pretty','MountingHole_2.2mm_M2'); f.SetFPID(pcbnew.LIB_ID('MountingHole','MountingHole_2.2mm_M2')); f.SetReference(f'H{i+1}'); f.Reference().SetVisible(False); f.SetAttributes(pcbnew.FP_EXCLUDE_FROM_BOM|pcbnew.FP_EXCLUDE_FROM_POS_FILES); b.Add(f); f.SetPosition(P(x,y))
# --- outline, texts ---
s=pcbnew.PCB_SHAPE(b,pcbnew.SHAPE_T_RECT); s.SetStart(P(0,0)); s.SetEnd(P(W,H)); s.SetLayer(pcbnew.Edge_Cuts); s.SetWidth(mm(.1)); b.Add(s)
def text(t,x,y,h=.8,j=0,layer=pcbnew.F_SilkS):
    o=pcbnew.PCB_TEXT(b); o.SetText(t); o.SetPosition(P(x,y)); o.SetLayer(layer); o.SetTextSize(P(h,h)); o.SetTextThickness(mm(max(.1,h*.15)))
    o.SetHorizJustify({0:pcbnew.GR_TEXT_H_ALIGN_CENTER,1:pcbnew.GR_TEXT_H_ALIGN_LEFT,2:pcbnew.GR_TEXT_H_ALIGN_RIGHT}[j])
    if layer==pcbnew.B_SilkS: o.SetMirrored(True)
    b.Add(o)
sh=lambda n:n.replace('IO','').replace('+','')
for i,n in enumerate(L): text(sh(n),5.4,8.5+2.54*i,.8,1)
for i,n in enumerate(RH): text(sh(n),63.8 if i%2==0 else 69.7,8.5+2.54*(i//2),.7,2 if i%2==0 else 1)
text('5G ANT',20.2,4.6); text('eSIM',18.5,33); text('NANO SIM',14.2,58.5); text('microSD',34,56.6); text('BOOT',56.5,1.3); text('RST',61.6,12.4)
text('ESP32-S31 SIM BOARD r0.1',36,30,1.2,0,pcbnew.B_SilkS); text('receive only - untested design',36,33,1,0,pcbnew.B_SilkS)
# --- RF line: 0.35 mm over GND on layer 2 = about 50 ohm ---
def tr(n,pts,w,l=F):
    for a,c in zip(pts,pts[1:]):
        t=pcbnew.PCB_TRACK(b); t.SetStart(P(*a)); t.SetEnd(P(*c)); t.SetWidth(mm(w)); t.SetLayer(l); t.SetNet(net(n)); t.SetLocked(True); b.Add(t)
def via(n,x,y):
    v=pcbnew.PCB_VIA(b); v.SetPosition(P(x,y)); v.SetWidth(mm(.6)); v.SetDrill(mm(.3)); v.SetNet(net(n)); v.SetLocked(True); b.Add(v)
tr('RF_ANT',[(12,2.1),(12,6.19)],.35); tr('RF_UFL',[(12,7.21),(12,9.88)],.35)
for y in (4.4,5.6,6.8,7.6,9.0): via('GND',10.9,y); via('GND',14.0,y)
for x,y in ((9.2,1.2),(9.2,2.6),(14.8,1.2),(14.8,2.6)): via('GND',x,y)
# heat and current: LDO tab, module ground pad
for x in (62.4,63.4,64.4,65.4): via('3V3',x,45.2)
tr('3V3',[(62.4,45.2),(65.4,45.2)],.5); tr('3V3',[(64,45.2),(64,46.85)],2)
for x,y in ((38,16.34),(38,19.66),(36.34,18),(39.66,18)): via('GND',x,y)
# --- pours ---
def pour(n,l,pr=0):
    z=pcbnew.ZONE(b); z.SetLayer(l); z.SetNet(net(n)); z.SetAssignedPriority(pr); z.SetLocalClearance(mm(.2)); z.SetMinThickness(mm(.2)); z.SetThermalReliefGap(mm(.25)); z.SetThermalReliefSpokeWidth(mm(.3)); z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    o=z.Outline(); o.NewOutline(); [o.Append(mm(x),mm(y)) for x,y in ((.4,.4),(W-.4,.4),(W-.4,H-.4),(.4,H-.4))]; b.Add(z)
for n,l in (('GND',G1),('3V3',P2),('GND',F),('GND',B)): pour(n,l)
pcbnew.SaveBoard(sys.argv[1],b)
with open(HERE+'/production/bom.csv','w',newline='') as f:
    w=csv.writer(f); w.writerow(['Designator','Qty','Value','Footprint','Part','Fitted','Note']); g={}
    for r,v,fp,m,d,n in parts: g.setdefault((v,fp,m,d,n if v!='100nF' else ''),[]).append(r)
    for (v,fp,m,d,n),r in g.items(): w.writerow([','.join(r),len(r),v,fp.split(':')[1],m,'no' if d else 'yes',n])
with open(HERE+'/pinout.csv','w',newline='') as f:
    w=csv.writer(f); w.writerow(['Net','Pins']); m={}
    for fp in b.GetFootprints():
        for p in fp.Pads():
            if p.GetNetname() not in ('','GND'): m.setdefault(p.GetNetname(),set()).add(f'{fp.GetReference()}.{p.GetNumber()}')
    for k in sorted(m): w.writerow([k,' '.join(sorted(m[k]))])
