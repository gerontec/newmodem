#!/usr/bin/env python3
"""Places the parts and nets of the board. Usage: build.py OUT.kicad_pcb"""
import sys, os, csv, pcbnew
from pcbnew import VECTOR2I, FromMM as mm
HERE=os.path.dirname(os.path.abspath(__file__)); LIB='/usr/share/kicad/footprints/'
W,H=150,62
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
mod.update({'14':'ETH_TXD0','15':'ETH_TXD1','16':'ETH_MDC','17':'ETH_MDIO','18':'ETH_TXEN','19':'ETH_CLK','21':'ETH_CRS','22':'IO16','23':'IO17','24':'ETH_RXD1','25':'ETH_RXD0',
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
add('J1','SMA for U1','Connector_Coaxial:SMA_Samtec_SMA-J-P-H-ST-EM1_EdgeMount',12,2.1,90,{'1':'RF_ANT','2':'GND'},'SMA-J-P-H-ST-EM1',dnp=True,ref_at=(17.2,2.5),note='only with antenna jacks on the board')
add('C4','DNP',C4,12.48,5.25,0,two('RF_ANT','GND'),dnp=True,note='matching')
add('R4','0R',R4,12,6.7,90,two('RF_UFL','RF_ANT'),dnp=True,note='only with antenna jacks on the board')
add('C5','DNP',C4,12.48,8.2,0,two('RF_UFL','GND'),dnp=True,note='matching')
add('J2','U.FL','Connector_Coaxial:U.FL_Hirose_U.FL-R-SMT-1_Vertical',12,11.4,-90,{'1':'RF_UFL','2':'GND'},'U.FL-R-SMT-1(10)',dnp=True,ref_at=(12,14.4),note='only with antenna jacks on the board')
# --- 3.0 V for a SIM that U1 reads itself ---
# SIM cards take 3.30 V at most, so they get their own 3.0 V
add('U4','XC6206P302MR','Package_TO_SOT_SMD:SOT-23',12.6,20.6,0,{'1':'GND','2':'VSIM','3':'+5V'},'XC6206P302MR-G',ref_at=(12.6,18.4),note='3.0 V for the eSIM')
add('C15','1uF',C4,16.0,20.6,90,two('+5V','GND'))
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
add('U3','AMS1117-3.3','Package_TO_SOT_SMD:SOT-223-3_TabPin2',64,50,90,{'1':'GND','2':'3V3','3':'+5V'},'AMS1117-3.3',ref_at=(64,50))
add('C12','22uF',C8,69.4,52.5,90,two('+5V','GND'),note='10 V X5R')
add('C13','22uF',C8,58.2,44.2,180,two('3V3','GND'),note='10 V X5R')
add('C14','100nF',C4,58.2,46.2,180,two('3V3','GND'))

# --- LTE modem: M.2 key B socket, card 30 x 42 mm (H7) or 30 x 52 mm (H6). Pins from the Fibocom FM150 manual ---
MX,MY=120,7
m2={str(k):'GND' for k in (3,5,11,27,33,39,45,51,57,71)}
m2.update({str(k):'VMODEM' for k in (2,4,70,72,74)})
m2.update({'6':'IO45','7':'MDM_DP','8':'IO46','9':'MDM_DN','10':'MDM_LED','67':'MDM_RST','30':'UIM1_RST','32':'UIM1_CLK','34':'UIM1_IO','36':'UIM1_VCC','42':'UIM2_IO','44':'UIM2_CLK','46':'UIM2_RST','48':'UIM2_VCC','MP':'GND'})
add('J8','M.2 key B, 4.2 mm','Connector_PCBEdge:TE_M.2_B_2x38-1MP_P0.5mm',MX,MY,0,m2,'TE 2199230-3',ref_at=(133.5,7),note='check key and height before ordering')
for h,y in (('H6',52),('H7',42)):
    f=pcbnew.FootprintLoad(LIB+'MountingHole.pretty','MountingHole_3.2mm_M3'); f.SetFPID(pcbnew.LIB_ID('MountingHole','MountingHole_3.2mm_M3')); f.SetReference(h); f.Reference().SetVisible(False); f.SetAttributes(pcbnew.FP_EXCLUDE_FROM_BOM|pcbnew.FP_EXCLUDE_FROM_POS_FILES); b.Add(f); f.SetPosition(P(MX,MY-.25+y))
for i,y in enumerate((12,25,38,51)):
    add(f'J{9+i}',f'SMA modem {i+1}','Connector_Coaxial:SMA_Samtec_SMA-J-P-H-ST-EM1_EdgeMount',W-2.1,y,0,{'1':f'RF{i+1}','2':'GND'},'SMA-J-P-H-ST-EM1',dnp=True,ref_at=(W-6,y+3.4),note='only with antenna jacks on the board')
    add(f'J{13+i}','U.FL','Connector_Coaxial:U.FL_Hirose_U.FL-R-SMT-1_Vertical',W-11,y,180,{'1':f'RF{i+1}','2':'GND'},'U.FL-R-SMT-1(10)',dnp=True,ref_at=(W-11,y-3.3),note='only with antenna jacks on the board')
# --- 3.7 V, 5 A for the modem: 0.76 V x (1 + 38.3k/10k) ---
add('U5','TPS565208','Package_TO_SOT_SMD:TSOT-23-6',83,33,0,{'1':'GND','2':'SW','3':'+5V','4':'FB','5':'EN5','6':'BST'},'TPS565208DDCR',ref_at=(80.3,30.2))
add('L1','2.2uH','Inductor_SMD:L_Sunlord_MWSA0604S',76,33,0,{'1':'VMODEM','2':'SW'},'MWSA0604S-2R2MT',ref_at=(76,33),note='at least 7 A saturation')
add('C17','10uF',C8,81.7,37.4,-90,two('+5V','GND'),note='16 V X5R')
add('C18','10uF',C8,84.1,37.4,-90,two('+5V','GND'),note='16 V X5R')
add('C19','100nF',C4,83,30.4,180,two('BST','SW'))
add('C20','22uF',C8,78.4,27.4,0,two('VMODEM','GND'),note='10 V X5R')
add('C21','22uF',C8,78.4,24.9,0,two('VMODEM','GND'),note='10 V X5R')
TA='Capacitor_Tantalum_SMD:CP_EIA-7343-31_Kemet-D'
add('C22','220uF',TA,75,16,90,two('VMODEM','GND'),'polymer, 6.3 V, low ESR',ref_at=(72,16))
add('C23','220uF',TA,80.2,16,90,two('VMODEM','GND'),'polymer, 6.3 V, low ESR',ref_at=(83.2,16))
add('R21','38.3k 1%',R4,87,32,0,two('FB','VMODEM')); add('R22','10k 1%',R4,87,33.2,0,two('FB','GND')); add('R23','100k',R4,87,34.4,0,two('EN5','+5V'))
# --- modem control: on by default, so that a Linux host needs nothing else; U1 can switch it off or reset it ---
add('R24','330R',R4,82.5,22.4,0,two('MDM_LED','LEDM_K'))
add('D4','blue','LED_SMD:LED_0603_1608Metric',86.3,22.4,180,two('LEDM_K','3V3'),'0603 blue',ref_at=(86.3,21))
add('R25','10k',R4,82.5,24,0,two('IO45','3V3')); add('R26','10k',R4,82.5,25.4,0,two('IO46','3V3')); add('R27','100k',R4,82.5,26.8,0,two('IO47','GND'))
add('Q1','BSS138','Package_TO_SOT_SMD:SOT-23',86.6,26,0,{'1':'IO47','2':'GND','3':'MDM_RST'},'BSS138',ref_at=(86.6,28.4))
# --- two nano SIMs, one per operator, at the two SIM ports of the modem ---
for a,(c,x,y,lab) in enumerate((('UIM1',97,54.2,'SIM 1'),('SIM2',97.4,29.6,'SIM 2'))):
    add(f'J{3 if a==0 else 17}',lab,'Connector_Card:nanoSIM_Hinged_CUI_NSIM-2-C',x,y,0,{'1':c+'_VCC','2':c+'_RST','3':c+'_CLK','5':'GND','7':c+'_IO','SH':'GND'},'NSIM-2-C',ref_at=(x,y+1.3))
    add('D1' if a==0 else 'D5','SMF05C','Package_TO_SOT_SMD:SOT-363_SC-70-6',x,y-9.8,90,{'1':c+'_CLK','2':'GND','3':c+'_IO','4':c+'_RST','6':c+'_VCC'},'SMF05C',ref_at=(x+2.4,y-10.8))
    add(f'C{8+16*a}','100nF',C4,x-3.5,y-9.3,180,two(c+'_VCC','GND')); add(f'C{9+16*a}','1uF',C4,x-3.5,y-10.6,180,two(c+'_VCC','GND')); add(f'R{7+a}','10k',R4,x+4.5,y-9.3,0,two(c+'_IO',c+'_VCC'))
S4=('VCC','RST','CLK','IO')
for i,s in enumerate(S4): add(f'R{38+i}',('0R','0R','22R','0R')[i],R4,90.9,3.6+1.25*i,0,two('SIM2_'+s,'UIM2_'+s),note='SIM 2 at the modem')
# --- eSIM: read by U1 by default; R30-R33 instead of R38-R41 give it to the modem in place of SIM 2 ---
add('U2','eSIM MFF2','Package_DFN_QFN:DFN-8-1EP_6x5mm_P1.27mm_EP4x4mm',81.5,5.6,0,{'1':'GND','3':'ESIM_IO','6':'ESIM_CLK','7':'ESIM_RST','8':'ESIM_VCC'},'eUICC in MFF2 (DFN-8 6x5)',dnp=True,ref_at=(81.5,1.9),note='optional; exposed pad not connected')
for i,s in enumerate(S4):
    add(f'R{30+i}',('0R','0R','22R','0R')[i],R4,87.1,3.6+1.25*i,0,two('ESIM_'+s,'UIM2_'+s),dnp=True,note='eSIM at the modem instead of SIM 2')
    add(f'R{34+i}',('0R','0R','22R','0R')[i],R4,75.6,3.6+1.25*i,0,two(('VSIM','IO48','IO49','IO50')[i],'ESIM_'+s),note='eSIM at U1')
add('C6','100nF',C4,83.2,9.6,0,two('ESIM_VCC','GND')); add('C7','1uF',C4,80.8,9.6,0,two('ESIM_VCC','GND')); add('R5','10k',R4,78.2,9.6,0,two('ESIM_IO','ESIM_VCC'))
add('C16','1uF',C4,12.6,23.2,0,two('VSIM','GND'))
add('F1','4A','Fuse:Fuse_1812_4532Metric',62.8,57.4,180,two('+5V','VBUS'),'1812L400/12GR',ref_at=(62.8,54.8),note='resettable fuse, holds 4 A at 25 C, 3.16 A at 50 C')
# --- USB-C to the Linux host: carries the modem's USB 2.0 only; the board takes no power from it ---
add('J18','USB-C modem','Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12',97.4,3.35,180,{**{k:'GND' for k in ('A1','A12','B1','B12','SH')},**{k:'VHOST' for k in ('A4','A9','B4','B9')},'A5':'CC3','B5':'CC4','A6':'MDM_DP','B6':'MDM_DP','A7':'MDM_DN','B7':'MDM_DN'},'TYPE-C-31-M-12',ref_at=(97.4,3))
add('D6','USBLC6-2SC6','Package_TO_SOT_SMD:SOT-23-6',98.4,12.2,0,{'1':'MDM_DN','6':'MDM_DN','2':'GND','3':'MDM_DP','4':'MDM_DP','5':'VHOST'},'USBLC6-2SC6',ref_at=(101.6,12.2))
add('R47','5.1k',R4,94.3,10.4,180,two('CC3','GND')); add('R48','5.1k',R4,94.3,11.7,180,two('CC4','GND'))
# --- Ethernet: LAN8720A on the RMII pins of U1 (first set in ESP-IDF: 8, 9, 12, 13, 15, 18, 19), MDC IO10, MDIO IO11 ---
add('U8','LAN8720A','Package_DFN_QFN:HVQFN-24-1EP_4x4mm_P0.5mm_EP2.5x2.5mm',15.5,31.5,180,{'1':'3V3','2':'ETH_L2','3':'ETH_L1','4':'ETH_X2','5':'ETH_X1','6':'ETH_CR','7':'ETH_RXD1','8':'ETH_RXD0','9':'3V3','11':'ETH_CRS','12':'ETH_MDIO','13':'ETH_MDC','14':'ETH_REF','15':'ETH_RST','16':'ETH_TXEN','17':'ETH_TXD0','18':'ETH_TXD1','19':'3V3','20':'ETH_TN','21':'ETH_TP','22':'ETH_RN','23':'ETH_RP','24':'ETH_BIAS','25':'GND'},'LAN8720A-CP-TR',ref_at=(12.2,28.4),note='address 0; gives the 50 MHz clock to U1')
add('Y1','25MHz','Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm',21.4,31.5,90,{'1':'ETH_X1','2':'GND','3':'ETH_X2','4':'GND'},'25 MHz, CL 10 pF, 3225',ref_at=(23.8,29.2))
add('C39','15pF',C4,21.4,34.4,0,two('ETH_X1','GND'),note='adjust to the crystal'); add('C40','15pF',C4,21.4,28.6,0,two('ETH_X2','GND'),note='adjust to the crystal')
add('R55','33R',R4,10.6,30.6,180,two('ETH_REF','ETH_CLK'))
add('R56','10k',R4,10.6,31.9,180,two('ETH_RST','3V3')); add('C41','1uF',C4,10.6,33.2,180,two('ETH_RST','GND'))
add('R57','1.5k',R4,10.6,29.3,180,two('ETH_MDIO','3V3')); add('R58','12.1k 1%',R4,19.2,37,90,two('ETH_BIAS','GND')); add('R59','10k',R4,21.4,35.7,0,two('ETH_L2','GND'),note='selects the clock output')
add('C42','1uF',C4,18.4,27.2,0,two('ETH_CR','GND')); add('C43','100nF',C4,10.6,34.5,180,two('3V3','GND')); add('C44','100nF',C4,15.5,27.2,0,two('3V3','GND')); add('C45','100nF',C4,18.4,25.9,0,two('3V3','GND')); add('C46','10uF',C8,8.2,37.6,90,two('3V3','GND'))
for i,s in enumerate(('TN','TP','RN','RP')): add(f'R{60+i}','49.9R 1%',R4,11+1.9*i,38,90,two('ETH_'+s,'3V3'))
add('J20','RJ45 100M','Connector_RJ:RJ45_Hanrun_HR911105A_Horizontal',10.7,44.9,0,{'1':'ETH_TP','2':'ETH_TN','3':'ETH_RP','6':'ETH_RN','4':'3V3','5':'3V3','8':'GND','SH':'GND','9':'ETH_LA','10':'GND','12':'ETH_LB','11':'GND'},'HR911105A',ref_at=(15.1,53))
add('C47','100nF',C4,21.6,38,90,two('3V3','GND')); add('R64','330R',R4,23,38,90,two('ETH_L1','ETH_LA')); add('R65','330R',R4,24.4,38,90,two('ETH_L2','ETH_LB'))
# --- buttons, LED ---
SW='Button_Switch_SMD:Panasonic_EVQPUJ_EVQPUA'
add('SW1','BOOT',SW,56.5,5,0,two('BOOT','GND'),'EVQPUJ02K',ref_at=(56.5,8))
add('SW2','RESET',SW,56.5,12.4,0,two('EN','GND'),'EVQPUJ02K',ref_at=(56.5,15.4))
add('D3','green','LED_SMD:LED_0603_1608Metric',56.5,19,0,two('GND','LED_A'),'0603 green',ref_at=(56.5,17.6))
add('R20','1k',R4,56.5,20.8,0,two('LED','LED_A'))
# --- headers ---
L=['+5V','GND','3V3']+[f'IO{i}' for i in [2,3,0,1,4,5,6,7,16,17]]+['GND']
add('J6','1x14','Connector_PinHeader_2.54mm:PinHeader_1x14_P2.54mm_Vertical',3.4,8.5,0,{str(i+1):n for i,n in enumerate(L)},'2.54 mm header',ref_at=(3.4,6.2))
RH=['3V3','+5V','GND','IO60','RX0','TX0']+[f'IO{i}' for i in range(57,41,-1)]+['IO39','IO38','GND','GND']
add('J7','2x13','Connector_PinHeader_2.54mm:PinHeader_2x13_P2.54mm_Vertical',65.6,8.5,0,{str(i+1):n for i,n in enumerate(RH)},'2.54 mm header',ref_at=(66.9,6.2))
for i,(x,y) in enumerate([(3,3),(W-3,3),(W-3,H-3),(2.9,H-3),(69,3)]):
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
text('U1 ANT',20.2,4.6); text('eSIM',75.6,2.2); text('SIM 1',97,58.2); text('SIM 2',97.4,33.6); text('LINUX HOST',104.2,1.4,.8); text('POWER 5V 3A',44.6,60.6,.8); text('LTE MODEM  M.2 30x42',MX,27,1.5); text('FM101-GL',MX,30,1.2); [text(f'ANT{i+1}',W-6.2,y-2.6) for i,y in enumerate((12,25,38,51))]; text('microSD',34,56.6); text('ETHERNET',15.1,55.5); text('BOOT',56.5,1.3); text('RST',61.6,12.4)
text('LTE USB GATEWAY r0.3',36,30,1.2,0,pcbnew.B_SilkS); text('untested design',36,33,1,0,pcbnew.B_SilkS)
# --- RF line: 0.35 mm over GND on layer 2 = about 50 ohm ---
def tr(n,pts,w,l=F):
    for a,c in zip(pts,pts[1:]):
        t=pcbnew.PCB_TRACK(b); t.SetStart(P(*a)); t.SetEnd(P(*c)); t.SetWidth(mm(w)); t.SetLayer(l); t.SetNet(net(n)); t.SetLocked(True); b.Add(t)
def via(n,x,y):
    v=pcbnew.PCB_VIA(b); v.SetPosition(P(x,y)); v.SetWidth(mm(.6)); v.SetDrill(mm(.3)); v.SetNet(net(n)); v.SetLocked(True); b.Add(v)
tr('RF_ANT',[(12,2.1),(12,6.19)],.35); tr('RF_UFL',[(12,7.21),(12,9.88)],.35)
for y in (4.4,5.6,6.8,7.6,9.0): via('GND',10.9,y); via('GND',14.0,y)
for x,y in ((9.2,1.2),(9.2,2.6),(14.8,1.2),(14.8,2.6)): via('GND',x,y)

# --- modem: card outline, no top tracks below it ---
s=pcbnew.PCB_SHAPE(b,pcbnew.SHAPE_T_RECT); s.SetStart(P(MX-15,MY+5.6)); s.SetEnd(P(MX+15,MY-.25+52)); s.SetLayer(pcbnew.F_SilkS); s.SetWidth(mm(.15)); b.Add(s)
z=pcbnew.ZONE(b); z.SetIsRuleArea(True); z.SetLayer(F); z.SetDoNotAllowTracks(True); z.SetDoNotAllowVias(False); z.SetDoNotAllowPads(False); z.SetDoNotAllowZoneFills(False); z.SetDoNotAllowFootprints(False); o=z.Outline(); o.NewOutline(); [o.Append(mm(x),mm(y)) for x,y in ((MX-14.6,17),(MX+14.6,17),(MX+14.6,56),(MX-14.6,56))]; b.Add(z)
# keep the router away from the board edge
for x0,y0,x1,y1 in ((0,0,W,.65),(0,H-.65,W,H),(0,0,.65,H),(W-.65,0,W,H)):
    z=pcbnew.ZONE(b); z.SetIsRuleArea(True); z.SetLayerSet(pcbnew.LSET.AllCuMask()); z.SetDoNotAllowTracks(True); z.SetDoNotAllowVias(True); z.SetDoNotAllowPads(False); z.SetDoNotAllowZoneFills(False); z.SetDoNotAllowFootprints(False); o=z.Outline(); o.NewOutline(); [o.Append(mm(x),mm(y)) for x,y in ((x0,y0),(x1,y0),(x1,y1),(x0,y1))]; b.Add(z)
# USB 2.0 high speed to the modem: 0.25 mm with 0.2 mm gap over GND = about 90 ohm
def pair(c,d):
    import math
    out=[]
    for i,(x,y) in enumerate(c):
        n=[]
        for a,e in ((i-1,i),(i,i+1)):
            if a<0 or e>=len(c): continue
            dx,dy=c[e][0]-c[a][0],c[e][1]-c[a][1]; h=math.hypot(dx,dy); n.append((-dy/h,dx/h))
        nx,ny=sum(k[0] for k in n)/len(n),sum(k[1] for k in n)/len(n); q=nx*nx+ny*ny; out.append((x+d*nx/q,y+d*ny/q))
    return out
c=[(100.8,12.2),(105.6,12.2),(107,10.8),(107,2.2),(107.8,1.4),(111.9,1.4),(112.5,2),(112.5,3.2)]
tr('MDM_DP',[(99.54,13.15),(100.1,13.15)]+pair(c,.225)+[(112.25,3.23)],.25); tr('MDM_DN',[(99.54,11.25),(100.1,11.25)]+pair(c,-.225)+[(112.75,3.23)],.25)
for i,y in enumerate((12,25,38,51)):
    tr(f'RF{i+1}',[(W-11+1.52,y),(W-2.1,y)],.35)
    for x in (W-8,W-6.6,W-5.2): via('GND',x,y-1.1); via('GND',x,y+1.1)
# currents
tr('VBUS',[(56.45,54.6),(56.45,53)],.6); tr('VBUS',[(56.45,52.95),(60,52.95)],.8); tr('VBUS',[(60,52.95),(60,57.4),(60.7,57.4)],.8)
tr('+5V',[(64.9,57.4),(71.4,57.4)],2)
for x in (69,69.9,70.8,71.7): via('+5V',x,56.9); via('+5V',x,57.9)
tr('+5V',[(69,57.4),(86.2,57.4),(87.6,56),(87.6,36.4)],2,B)
for y in (36,36.9): via('+5V',86.8,y); via('+5V',87.7,y)
tr('+5V',[(87.6,36.4),(81.7,36.4)],1.1); tr('+5V',[(81.86,36.3),(81.86,33.95)],.6)
tr('SW',[(81.86,33),(79.2,33)],.6)
tr('VMODEM',[(73.2,33),(73.2,20.5),(74.6,19.1)],2.8); tr('VMODEM',[(74.6,19.1),(85,19.1)],2)
tr('VMODEM',[(73.2,27.4),(77.4,27.4)],1); tr('VMODEM',[(73.2,24.9),(77.4,24.9)],1)
for x in (82.6,83.5,84.4,85.3): via('VMODEM',x,18.6); via('VMODEM',x,19.6)
tr('VMODEM',[(83,19.1),(85.2,19.1),(89.7,14.6),(129.5,14.6)],2.5,B)
tr('GND',[(81.86,32.05),(81.4,31.2)],.6); via('GND',81.4,31.2); via('GND',80.7,30.7); tr('GND',[(81.4,31.2),(80.7,30.7)],.6)
for x in (81.7,84.1): tr('GND',[(x,38.35),(x,39.6)],.9); via('GND',x-.4,39.6); via('GND',x+.4,39.6)
for x in (75,80.2): tr('GND',[(x,12.9),(x,11)],1.5); [via('GND',x+d,11) for d in (-.8,0,.8)]
for x0,x1,pins in ((109.2,111.1,(111,111.5)),(127.9,130.4,(128,128.5,129))):
    tr('VMODEM',[(x0,13.3),(x1,13.3)],.9)
    for x in pins: tr('VMODEM',[(x,10.77),(x,13)],.3)
    for k in range(3): via('VMODEM',x0+.1+k*(x1-x0-.2)/2,14.4); tr('VMODEM',[(x0+.1+k*(x1-x0-.2)/2,13.3),(x0+.1+k*(x1-x0-.2)/2,14.4)],.5)
for x in (14.8,16.2):
    for y in (30.8,32.2): via('GND',x,y)
# heat and current: LDO tab, module ground pad
for x in (62.4,63.4,64.4,65.4): via('3V3',x,45.2)
tr('3V3',[(62.4,45.2),(65.4,45.2)],.5); tr('3V3',[(64,45.2),(64,46.85)],2)
for x,y in ((38,16.34),(38,19.66),(36.34,18),(39.66,18)): via('GND',x,y)
# --- pours ---
def pour(n,l,pr=0,x0=0,x1=None):
    z=pcbnew.ZONE(b); z.SetLayer(l); z.SetNet(net(n)); z.SetAssignedPriority(pr); z.SetLocalClearance(mm(.2)); z.SetMinThickness(mm(.2)); z.SetThermalReliefGap(mm(.25)); z.SetThermalReliefSpokeWidth(mm(.3)); z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    o=z.Outline(); o.NewOutline(); [o.Append(mm(x),mm(y)) for x,y in ((x0+.4,.4),((x1 or W)-.4,.4),((x1 or W)-.4,H-.4),(x0+.4,H-.4))]; b.Add(z)
for n,l in (('GND',G1),('GND',F),('GND',B)): pour(n,l)
pour('3V3',P2)
pcbnew.SaveBoard(sys.argv[1],b)
parts+=[('M1','LTE modem','x:M.2 30x42 card','Fibocom FM101-GL-00',False,'on the Telekom list; plugged in'),('-','spacer 2.5 mm, M3 screw and nut','x:-','',False,'holds M1'),('-','2 x cable MHF4 to SMA jack, 100-150 mm','x:-','',False,'M1 to the wall of the case'),('-','2 x LTE antenna, SMA','x:-','',False,'700-2700 MHz, 50 ohm'),('-','cable U.FL to SMA jack, 100-150 mm','x:-','',False,'U1 to the wall of the case'),('-','antenna for U1, SMA','x:-','',False,'')]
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
