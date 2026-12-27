#!/usr/bin/env python3
"""Draws the KiCad schematic from the nets of the board, so both always agree. Usage: schematic.py"""
import pcbnew, re, uuid, os
HERE=os.path.dirname(os.path.abspath(__file__))+'/'; PRJ='s31-sim-board'
SYM=os.environ.get('KICAD10_SYMBOL_DIR','/usr/share/kicad/symbols')
U=lambda *k:str(uuid.uuid5(uuid.NAMESPACE_URL,'newmodem-gateway/'+'/'.join(map(str,k))))
b=pcbnew.LoadBoard(HERE+PRJ+'.kicad_pcb'); FP={f.GetReference():f for f in b.GetFootprints()}
NET={}
for r,f in FP.items():
    for p in f.Pads():
        if p.GetNumber(): NET[(r,p.GetNumber())]=p.GetNetname()
q=lambda s:'"'+str(s).replace('"','\\"')+'"'; n=lambda v:f'{v:.4f}'.rstrip('0').rstrip('.')
FX=lambda s=1.27,j='',extra='':f'(effects (font (size {s} {s}){extra}){f" (justify {j})" if j else ""})'
LIBS={}; OWN={}
def std(lib,name):
    k=f'{lib}:{name}'
    if k not in LIBS:
        t=open(f'{SYM}/{lib}.kicad_sym').read(); i=t.index(f'\n\t(symbol "{name}"')+2; j=t.index('\n\t)',i)+3
        s=t[i:j]; assert '(extends' not in s,k; LIBS[k]=s.replace(f'(symbol "{name}"',f'(symbol "{k}"',1)
    return k
def box(name,left,right,bottom=(),w=30.48):
    """pins: (number or [numbers], name); None leaves a gap. Returns lib id and pin positions (y down)."""
    rows=max(len(left),len(right)); h=(rows+1)*2.54; pos={}; o=[]
    def pin(nums,nm,x,y,a):
        nums=[nums] if isinstance(nums,str) else nums
        for i,k in enumerate(nums):
            pos[k]=(x,-y); o.append(f'(pin passive line (at {n(x)} {n(y)} {a}) (length 2.54){" (hide yes)" if i else ""} (name {q(nm)} {FX()}) (number {q(k)} {FX()}))')
    for side,x,a in ((left,-w/2-2.54,0),(right,w/2+2.54,180)):
        for i,p in enumerate(side):
            if p: pin(p[0],p[1],x,h/2-2.54*(i+1),a)
    for i,p in enumerate(bottom): pin(p[0],p[1],2.54*2*(i-(len(bottom)-1)//2),-h/2-2.54,90)
    k='gateway:'+name
    body=lambda k,s:f'(symbol {q(k)} (pin_names (offset 1.016)) (exclude_from_sim no) (in_bom yes) (on_board yes) (property "Reference" "U" (at {n(-w/2)} {n(h/2+1.27)} 0) {FX(1.27,"left")}) (property "Value" {q(name)} (at {n(-w/2)} {n(-h/2-1.27)} 0) {FX(1.27,"left")}) (property "Footprint" "" (at 0 0 0) (hide yes) {FX()}) (property "Datasheet" "" (at 0 0 0) (hide yes) {FX()}) (property "Description" "" (at 0 0 0) (hide yes) {FX()}) (symbol {q(s+"_0_1")} (rectangle (start {n(-w/2)} {n(h/2)}) (end {n(w/2)} {n(-h/2)}) (stroke (width 0.254) (type default)) (fill (type background)))) (symbol {q(s+"_1_1")} {" ".join(o)}))'
    LIBS[k]=body(k,name); OWN[name]=body(name,name); return k,pos,w,h
class Sheet:
    def __init__(s,file,title,page): s.file,s.title,s.page,s.o,s.used,s.c=file,title,page,[],set(),0; SHEETS.append(s)
    def id(s): s.c+=1; return U(s.file,s.c)
    def sym(s,ref,lib,x,y,rot=0,rp=None,vp=None):
        f=FP[ref]; dnp='yes' if f.IsDNP() else 'no'; s.used.add(lib); done.add(ref)
        rp=rp or (x+2.54,y-1.27,'left'); vp=vp or (x+2.54,y+1.27,'left')
        pr=lambda k,v,p,hide='':f'(property {q(k)} {q(v)} (at {n(p[0])} {n(p[1])} {(360-rot)%180 if 0 else (90 if rot in (90,270) else 0)}){hide} {FX(1.27,p[2])})'
        fid=f.GetFPID(); fpn=str(fid.GetLibNickname())+':'+str(fid.GetLibItemName())
        s.o.append(f'(symbol (lib_id {q(lib)}) (at {n(x)} {n(y)} {rot}) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp {dnp}) (uuid {q(U("sym",ref))}) {pr("Reference",ref,rp)} {pr("Value",f.GetValue(),vp)} {pr("Footprint",fpn,(x,y,"left")," (hide yes)")} {pr("Datasheet","",(x,y,"left")," (hide yes)")} (instances (project {q(PRJ)} (path "/{U("root")}/{U("sheet",s.file)}" (reference {q(ref)}) (unit 1)))))')
    def gnd(s,x,y):
        s.c+=1; k=std('power','GND'); s.used.add(k); r=f'#PWR{s.page}{s.c:03d}'
        s.o.append(f'(symbol (lib_id {q(k)}) (at {n(x)} {n(y)} 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid {q(s.id())}) (property "Reference" {q(r)} (at {n(x)} {n(y+6.35)} 0) (hide yes) {FX()}) (property "Value" "GND" (at {n(x)} {n(y+3.81)} 0) {FX(1.0)}) (instances (project {q(PRJ)} (path "/{U("root")}/{U("sheet",s.file)}" (reference {q(r)}) (unit 1)))))')
    def flags(s,nets,x,y):
        k=std('power','PWR_FLAG'); s.used.add(k)
        for i,net in enumerate(nets):
            s.c+=1; r=f'#FLG{s.page}{s.c:03d}'; cx=x+i*20.32; s.label(net,cx,y,'D')
            s.o.append(f'(symbol (lib_id {q(k)}) (at {n(cx)} {n(y)} 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid {q(s.id())}) (property "Reference" {q(r)} (at {n(cx)} {n(y)} 0) (hide yes) {FX()}) (property "Value" "PWR_FLAG" (at {n(cx)} {n(y-3.8)} 0) {FX(1.0)}) (instances (project {q(PRJ)} (path "/{U("root")}/{U("sheet",s.file)}" (reference {q(r)}) (unit 1)))))')
    def end(s,ref,pin,x,y,d):
        """what hangs at a pin: d = side the pin points to (L R U D)"""
        net=NET.get((ref,pin),''); seen.add((ref,pin))
        if not net: s.o.append(f'(no_connect (at {n(x)} {n(y)}) (uuid {q(s.id())}))')
        elif net=='GND':
            if d in 'LR' and ref[0] in 'JU': s.label(net,x,y,d)
            elif d in 'LR':
                x2=x+(2.54 if d=='R' else -2.54); s.wire(x,y,x2,y); s.gnd(x2,y)
            else: s.gnd(x,y)
        else: s.label(net,x,y,d)
    def label(s,net,x,y,d):
        a,j={'L':(180,'right'),'R':(0,'left'),'U':(90,'left'),'D':(270,'right')}[d]
        s.o.append(f'(global_label {q(net)} (shape {"input" if net in RAILS else "bidirectional"}) (at {n(x)} {n(y)} {a}) {FX(1.27,j)} (uuid {q(s.id())}))')
    def wire(s,x,y,x2,y2): s.o.append(f'(wire (pts (xy {n(x)} {n(y)}) (xy {n(x2)} {n(y2)})) (stroke (width 0) (type default)) (uuid {q(s.id())}))')
    def text(s,t,x,y,z=2.0,bold=True): s.o.append(f'(text {q(t)} (exclude_from_sim no) (at {n(x)} {n(y)} 0) {FX(z,"left bottom"," (bold yes)" if bold else "")} (uuid {q(s.id())}))')
    def frame(s,t,x,y,x2,y2):
        s.o.append(f'(rectangle (start {n(x)} {n(y)}) (end {n(x2)} {n(y2)}) (stroke (width 0.15) (type dash)) (fill (type none)) (uuid {q(s.id())}))'); s.text(t,x+1.27,y+4.2)
    def box(s,ref,x,y,left,right,bottom=(),w=30.48,name=None):
        k,pos,w,h=box(name or re.sub(r'[^\w.-]','_',FP[ref].GetValue()),left,right,bottom,w)
        # snap the pins to the 1.27 mm grid
        y=round((y-h/2)/1.27)*1.27+h/2 if abs(h/2%1.27)>1e-6 else y
        s.sym(ref,k,x,y,0,(x-w/2,y-h/2-1.27,'left'),(x-w/2,y+h/2+(8.9 if bottom else 1.9),'left'))
        done_xy=set()
        for p,(px,py) in pos.items():
            seen.add((ref,p))
            if (px,py) in done_xy: continue
            done_xy.add((px,py)); d='L' if px<-w/2 else 'R' if px>w/2 else 'D'
            s.end(ref,p,x+px,y+py,d)
    def row(s,ref,x,y):
        """two-pin part lying between two labels, pin 1 left"""
        c=ref[0]; v=FP[ref].GetValue(); up=(x,y-2.8,'')
        if c=='D':   # LED: cathode is pin 1
            s.sym(ref,std('Device','LED'),x,y,0,(x,y-3.6,''),(x,y+3.6,'')); e=3.81
        elif c=='S': s.sym(ref,std('Switch','SW_Push'),x,y,0,(x,y-4.6,''),(x,y+2.6,'')); e=5.08
        else:
            k={'R':'R','C':'C','L':'L','F':'Polyfuse'}[c]; s.sym(ref,std('Device',k),x,y,90,(x,y-(3.6 if c in 'CF' else 2.6),''),(x,y+(3.8 if c in 'CF' else 2.8),'')); e=3.81
        s.end(ref,'1',x-e,y,'L'); s.end(ref,'2',x+e,y,'R')
    def rows(s,refs,x,y,step=10.16):
        for i,r in enumerate(refs): s.row(r,x,y+i*step)
    def bank(s,refs,x,y,step=15.24):
        """capacitors side by side on one rail"""
        net=NET[(refs[0],'1')]; s.label(net,x-5.08,y,'L'); s.wire(x-5.08,y,x,y)
        for i,r in enumerate(refs):
            assert NET[(r,'1')]==net and NET[(r,'2')]=='GND',r
            cx=x+i*step; seen.update({(r,'1'),(r,'2')}); pol=str(FP[r].GetFPID().GetLibItemName()).startswith('CP_')
            s.sym(r,std('Device','C_Polarized' if pol else 'C'),cx,y+3.81,0,(cx+2.8,y+2.5,'left'),(cx+2.8,y+5.4,'left')); s.gnd(cx,y+7.62)
            if i<len(refs)-1: s.wire(cx,y,cx+step,y); s.o.append(f'(junction (at {n(cx)} {n(y)}) (diameter 0) (color 0 0 0 0) (uuid {q(s.id())}))')
SHEETS=[]; done=set(); seen=set(); RAILS={'GND','3V3','+5V','VBUS','VMODEM','VSIM','VHOST'}
import sys; sys.path.insert(0,HERE)
exec(open(HERE+'schematic_sheets.py').read())
# --- nothing forgotten? ---
parts={r for r in FP if not r.startswith('H')}
assert parts==done,(parts-done,done-parts)
want={k for k in NET if k[0] in parts}; assert want==seen,(sorted(want-seen)[:20],sorted(seen-want)[:20])
head=lambda uid,paper,title:f'(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") (uuid {q(uid)}) (paper {q(paper)}) (title_block (title {q(title)}) (date "2026-12-27") (rev "r0.3") (company "github.com/gerontec/newmodem") (comment 1 "Designed, not built. MIT OR Apache-2.0"))\n'
for s in SHEETS:
    open(HERE+s.file,'w').write(head(U('file',s.file),'A3','LTE USB gateway: '+s.title)+'(lib_symbols\n'+'\n'.join(LIBS[k] for k in sorted(s.used))+'\n)\n'+'\n'.join(s.o)+'\n(embedded_fonts no)\n)\n')
o=[]; t=lambda s,x,y,z,bold='':o.append(f'(text {q(s)} (exclude_from_sim no) (at {x} {y} 0) {FX(z,"left bottom",bold)} (uuid {q(U("roottext",x,y))}))')
for s,(x,y,w,h) in zip(SHEETS,BLOCKS):
    o.append(f'(sheet (at {x} {y}) (size {w} {h}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (stroke (width 0.25) (type solid)) (fill (color 235 242 250 1)) (uuid {q(U("sheet",s.file))}) (property "Sheetname" {q(s.title)} (at {x} {y-1} 0) {FX(2,"left bottom")}) (property "Sheetfile" {q(s.file)} (at {x} {y+h+1} 0) {FX(1.2,"left top")}) (instances (project {q(PRJ)} (path "/{U("root")}" (page "{s.page}")))))')
for a in TEXTS: t(*a)
for x,y,x2,y2 in LINES: o.append(f'(polyline (pts (xy {x} {y}) (xy {x2} {y2})) (stroke (width 0.4) (type solid)) (uuid {q(U("line",x,y,x2,y2))}))')
open(HERE+PRJ+'.kicad_sch','w').write(head(U('root'),'A4','LTE USB gateway: overview')+'(lib_symbols)\n'+'\n'.join(o)+'\n(sheet_instances (path "/" (page "1")))\n(embedded_fonts no)\n)\n')
open(HERE+'gateway.kicad_sym','w').write('(kicad_symbol_lib (version 20241209) (generator "schematic_py") (generator_version "9.0")\n'+'\n'.join(OWN[k] for k in sorted(OWN))+'\n)\n')
open(HERE+'sym-lib-table','w').write('(sym_lib_table\n  (version 7)\n  (lib (name "gateway")(type "KiCad")(uri "${KIPRJMOD}/gateway.kicad_sym")(options "")(descr ""))\n)\n')
print(len(done),'parts on',len(SHEETS),'sheets')
