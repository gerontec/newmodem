# The six pages, read by schematic.py. Positions in mm; nets come from the board.
USBC=lambda:([(['A4','A9','B4','B9'],'VBUS'),None,('A5','CC1'),('B5','CC2'),None,(['A6','B6'],'D+'),(['A7','B7'],'D-'),None,('A8','SBU1'),('B8','SBU2')],[],[(['A1','A12','B1','B12'],'GND'),('SH','SHIELD')])
ESD6=([('1','IO1'),('3','IO2'),('5','VBUS')],[('6','IO1'),('4','IO2')],[('2','GND')])

s=Sheet('sch-power.kicad_sch','Power supply',2)
s.frame('USB-C: 5 V supply, programming of the ESP32-S31',15.24,17.78,403.86,91.44)
l,r,g=USBC(); s.box('J5',78.74,53.34,l,r,g,name='USB-C_16P')
s.rows(['F1','R16','R17'],165.1,40.64,15.24); s.box('D2',251.46,45.72,*ESD6,name='USBLC6-2SC6'); s.rows(['R18','R19'],345.44,40.64,15.24)
s.frame('3.3 V for ESP32-S31, Ethernet, microSD',15.24,96.52,205.74,165.1)
s.box('U3',104.14,121.92,[('3','VIN')],[('2','VOUT')],[('1','GND')]); s.bank(['C12'],40.64,142.24); s.flags(['+5V','GND'],25.4,33.02); s.bank(['C13','C14'],137.16,142.24)
s.frame('3.0 V for the eSIM (class B cards take 3.30 V at most)',210.82,96.52,403.86,165.1)
s.box('U4',299.72,121.92,[('3','VIN')],[('2','VOUT')],[('1','GND')]); s.bank(['C15'],241.3,142.24); s.bank(['C16'],340.36,142.24)
s.frame('3.7 V, 5 A for the modem: 0.76 V x (1 + 38.3k / 10k)',15.24,170.18,403.86,254)
s.box('U5',101.6,198.12,[('3','VIN'),('5','EN'),None],[('6','VBST'),('2','SW'),('4','VFB')],[('1','GND')]); s.rows(['C19','L1'],210.82,190.5,15.24); s.rows(['R21','R22','R23'],322.58,185.42,12.7)
s.bank(['C17','C18'],40.64,233.68); s.bank(['C20','C21','C22','C23'],152.4,233.68,20.32)

s=Sheet('sch-esp32.kicad_sch','ESP32-S31',3)
io=lambda a,b,f:[(str(p),f'IO{f+p-a}') for p in range(a,b+1)]
left=[(['3','4'],'3V3'),('5','EN'),('71','IO61 / BOOT'),None,('6','IO2'),('7','IO3'),('8','IO0'),('9','IO1')]+io(10,25,4)+[None]+io(27,32,20)+[None,('42','IO33 / USB D-'),('43','IO34 / USB D+'),('44','IO35')]
right=[('46','IO37'),('49','IO38'),('50','IO39'),('51','IO40')]+io(52,67,42)+[('68','TXD0'),('69','RXD0'),('70','IO60'),None]+[(str(p),'not used') for p in (33,34,35,36,37,38,39,40,41,45,91)]
g=[str(p) for p in (1,2,26,47,48,*range(72,91),*range(92,100))]
s.frame('Module ESP32-S31-WROOM-3U (radio by U.FL)',15.24,17.78,185.42,162.56); s.box('U1',99.06,86.36,left,right,[(g,'GND (31 pins)')],45.72)
s.frame('Reset, boot, LED, supply',15.24,167.64,185.42,276.86)
s.rows(['R1','C3','SW2'],58.42,185.42,12.7); s.rows(['R2','SW1','R3'],144.78,185.42,12.7); s.rows(['R20','D3'],58.42,226.06,12.7); s.bank(['C1','C2'],124.46,228.6)
hd=lambda k:[(str(i),str(i)) for i in k]
s.frame('Pin headers',190.5,17.78,294.64,162.56); s.box('J6',246.38,48.26,hd(range(1,15)),[],w=15.24,name='Header_1x14'); s.box('J7',243.84,119.38,hd(range(1,27,2)),hd(range(2,27,2)),w=15.24,name='Header_2x13')
s.frame('Antenna of the ESP32-S31, receive only (not fitted: cable to the case)',190.5,167.64,403.86,218.44); coax=([],[('1','signal'),('2','GND')])
s.box('J2',215.9,190.5,*coax,w=15.24,name='Coax_U.FL'); s.rows(['C5'],270.51,185.42); s.rows(['R4'],270.51,203.2); s.rows(['C4'],327.66,185.42); s.box('J1',370.84,190.5,*coax,w=15.24,name='Coax_SMA')
s.frame('microSD',299.72,17.78,403.86,162.56)
s.box('J4',363.22,45.72,[('4','VDD'),('5','CLK'),('3','CMD'),('7','DAT0'),('8','DAT1'),('1','DAT2'),('2','DAT3'),('10','DETECT')],[],[('6','VSS'),(['9','SH'],'SHIELD')],name='microSD')
s.rows(['R12','R11','R10'],325.12,86.36,12.7); s.rows(['R14','R13','R15'],375.92,86.36,12.7); s.bank(['C10','C11'],342.9,137.16)

s=Sheet('sch-modem.kicad_sch','LTE modem and USB to the Linux host',4)
names={'1':'CONFIG_3','20':'I2S_CLK','21':'CONFIG_0','22':'I2S_RX','24':'I2S_TX','40':'SIM2_DETECT','50':'PERST#','65':'VDD_1V8','66':'SIM1_DETECT','69':'CONFIG_1','75':'CONFIG_2'}
used={'6','7','8','9','10','67','30','32','34','36','42','44','46','48','2','4','70','72','74'}
gn=['3','5','11','27','33','39','45','51','57','71','MP']
nc=[str(k) for k in range(1,76) if not 12<=k<=19 and str(k) not in used and str(k) not in gn]
left=[(['2','4','70','72','74'],'+3.3V (3.1-4.4 V)'),None,('7','USB D+'),('9','USB D-'),None,('6','FULL_CARD_POWER_OFF#'),('8','W_DISABLE1#'),('67','RESET#'),('10','LED1#'),None,('36','UIM_PWR'),('30','UIM_RESET'),('32','UIM_CLK'),('34','UIM_DATA'),None,('48','UIM2_PWR'),('46','UIM2_RESET'),('44','UIM2_CLK'),('42','UIM2_DATA')]
s.frame('M.2 key B socket for the Fibocom FM101-GL',15.24,17.78,185.42,162.56); s.box('J8',106.68,83.82,left,[(k,names.get(k,'not used')) for k in nc],[(gn,'GND')],58.42,name='M.2_key_B')
s.frame('USB-C to the Linux host: data only, no supply',190.5,17.78,403.86,91.44); l,r,g=USBC(); s.box('J18',251.46,53.34,l,r,g,name='USB-C_16P'); s.box('D6',342.9,38.1,*ESD6,name='USBLC6-2SC6'); s.rows(['R47','R48'],342.9,63.5,12.7)
s.frame('Modem control by the ESP32-S31: on by default',190.5,96.52,403.86,162.56)
s.rows(['R25','R26','R27'],236.22,111.76,12.7); s.row('R24',317.5,111.76); s.row('D4',373.38,111.76)
s.sym('Q1',std('Transistor_FET','Q_NMOS_GSD'),320.04,142.24,0,(326.39,140.97,'left'),(326.39,143.51,'left'))
s.end('Q1','1',314.96,142.24,'L'); s.end('Q1','3',322.58,137.16,'U'); s.end('Q1','2',322.58,147.32,'D')
s.frame('Antenna jacks on the board (not fitted: the cables go straight to the case)',15.24,167.64,403.86,254)
for i in range(4):
    x=45.72+i*93.98; s.box(f'J{13+i}',x,195.58,*coax,w=15.24,name='Coax_U.FL'); s.box(f'J{9+i}',x,228.6,*coax,w=15.24,name='Coax_SMA')

s=Sheet('sch-sim.kicad_sch','SIM cards and eSIM',5)
sim=([('1','C1 VCC'),('2','C2 RST'),('3','C3 CLK'),('7','C7 I/O'),('6','C6'),('CD','DETECT')],[],[('5','C5 GND'),('SH','SHIELD')]); esd=([('6','6'),('4','4'),('1','1'),('3','3'),('5','5')],[],[('2','GND')])
for y,j,d,c,r,t in ((17.78,'J3','D1',['C8','C9'],'R7','SIM 1, for example Telekom: straight to the first SIM port of the modem'),(81.28,'J17','D5',['C24','C25'],'R8','SIM 2: check that the modem uses its second port')):
    s.frame(t,15.24,y,256.54,y+58.42); s.box(j,71.12,y+27.94,*sim,name='nano_SIM'); s.box(d,139.7,y+25.4,*esd,w=15.24,name='SMF05C'); s.bank(c,195.58,y+15.24); s.row(r,205.74,y+43.18)
s.frame('SIM 2 at the second SIM port (fitted)',261.62,17.78,403.86,139.7); s.rows(['R38','R39','R40','R41'],332.74,40.64,20.32)
s.frame('eSIM chip (MFF2), not fitted',15.24,144.78,157.48,256.54); s.box('U2',86.36,172.72,[('8','VCC'),('7','RST'),('6','CLK'),('3','I/O')],[('2','not used'),('4','not used'),('5','not used'),('9','pad, open')],[('1','GND')],name='eSIM_MFF2'); s.bank(['C6','C7'],55.88,208.28); s.row('R5',116.84,238.76)
s.frame('eSIM at the ESP32-S31 (fitted)',162.56,144.78,281.94,256.54); s.rows(['R34','R35','R36','R37'],222.25,170.18,20.32)
s.frame('eSIM at the modem instead of SIM 2 (not fitted)',287.02,144.78,403.86,256.54); s.rows(['R30','R31','R32','R33'],345.44,170.18,20.32)

s=Sheet('sch-ethernet.kicad_sch','Ethernet',6)
s.frame('PHY LAN8720A: address 0, gives the 50 MHz clock to the ESP32-S31',15.24,17.78,205.74,124.46)
s.box('U8',106.68,60.96,[('16','TXEN'),('17','TXD0'),('18','TXD1'),('11','CRS_DV / MODE2'),('8','RXD0 / MODE0'),('7','RXD1 / MODE1'),('10','RXER / PHYAD0'),('14','nINT / REFCLKO'),None,('13','MDC'),('12','MDIO'),('15','nRST'),None,('5','XTAL1'),('4','XTAL2')],
 [(['1','19'],'VDDA'),('9','VDDIO'),('6','VDDCR'),None,('21','TXP'),('20','TXN'),('23','RXP'),('22','RXN'),None,('24','RBIAS'),('3','LED1 / REGOFF'),('2','LED2 / nINTSEL')],[('25','GND')],45.72)
s.frame('Clock',210.82,17.78,403.86,68.58)
s.sym('Y1',std('Device','Crystal_GND24'),251.46,40.64,0,(254,33.02,'left'),(254,35.56,'left')); s.end('Y1','1',247.65,40.64,'L'); s.end('Y1','3',255.27,40.64,'R')
seen.update({('Y1','2'),('Y1','4')}); s.gnd(251.46,45.72)
s.rows(['C39','C40'],312.42,35.56,15.24); s.row('R55',368.3,43.18)
s.frame('Setup and supply',210.82,73.66,403.86,190.5); s.rows(['R57','R56','C41'],259.08,91.44,12.7); s.rows(['R58','R59','C42'],355.6,91.44,12.7); s.bank(['C43','C44','C45','C46','C47'],254,152.4,20.32)
s.frame('Network jack with transformer and LEDs',15.24,129.54,205.74,256.54)
s.box('J20',96.52,167.64,[('1','TD+'),('2','TD-'),('4','TCT'),None,('3','RD+'),('6','RD-'),('5','RCT')],[('9','LED green +'),('10','LED green -'),('12','LED yellow +'),('11','LED yellow -'),('7','not used')],[('8','GND'),('SH','SHIELD')],38.1,name='HR911105A')
s.rows(['R61','R60'],63.5,213.36,15.24); s.rows(['R63','R62'],152.4,213.36,15.24)
s.frame('LEDs of the jack',210.82,195.58,403.86,256.54); s.rows(['R64','R65'],302.26,215.9,17.78)

BLOCKS=[(25,40,60,26),(25,96,60,26),(120,40,65,26),(215,40,55,26),(120,96,65,26)]
TEXTS=[('LTE USB gateway, r0.3',25,24,4,' (bold yes)'),('5V 3A from USB-C J5',27,50,1.6),('3.3 V, 3.0 V and 3.7 V',27,55,1.6),('Fibocom FM101-GL (M.2), 2 antennas',122,50,1.6),('USB-C J18 to Linux / OpenWrt',122,55,1.6),('SIM 1 and SIM 2 at the modem',217,50,1.6),('eSIM chip, optional',217,55,1.6),('cell scanner, modem control',27,106,1.6),('microSD, pin headers',27,111,1.6),('LAN8720A, RJ45, 10/100 Mbit/s',122,106,1.6),
 ('3.7 V',98,51,1.6),('two SIM ports',191,51,1.6),('RMII',98,107,1.6),('3.3 V',57,82,1.6),('power, radio, reset: IO45-IO47',108,84,1.6),
 ('All connections between the pages are global labels of the same name. Drawn from the nets of the board by schematic.py.',25,150,1.6)]
LINES=[(85,53,120,53),(185,53,215,53),(85,109,120,109),(55,70.5,55,94),(80,92,125,70.5)]
