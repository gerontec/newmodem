#!/usr/bin/env python3
"""Takes over the routing and fills the copper. Usage: finish.py PLACED.kicad_pcb ROUTED.ses OUT.kicad_pcb"""
import sys, os, pcbnew
from pcbnew import FromMM as mm, VECTOR2I
b=pcbnew.LoadBoard(sys.argv[1]); assert pcbnew.ImportSpecctraSES(b,sys.argv[2])
gnd=b.FindNet('GND'); s=b.GetTracks(); W,H=150,62
# USB-C ground pads straight to the shell
for a,c,y in ((57.25,58.32,54.8),(50.75,49.68,54.8),(100.65,101.72,7.2),(94.15,93.08,7.2)):
    k=pcbnew.PCB_TRACK(b); k.SetStart(VECTOR2I(mm(a),mm(y))); k.SetEnd(VECTOR2I(mm(c),mm(y))); k.SetWidth(mm(.4)); k.SetLayer(pcbnew.F_Cu); k.SetNet(gnd); b.Add(k)
# GND stitching wherever there is room for a via
obs=[(t.GetEffectiveShape(),t.GetNetCode()) for t in s]+[(p.GetEffectiveShape(l),-1) for f in b.GetFootprints() for p in f.Pads() for l in p.GetLayerSet().CuStack()]
n=0
for i in range(61):
    for j in range(25):
        x,y=1.5+i*2.45,1.5+j*2.45
        if x>W-1 or y>H-1: continue
        c=pcbnew.SHAPE_CIRCLE(VECTOR2I(mm(x),mm(y)),mm(.3))
        if any(o.Collide(c,mm(.25)) for o,_ in obs): continue
        if any(f.GetReference()[0]=='H' and (f.GetPosition()-VECTOR2I(mm(x),mm(y))).EuclideanNorm()<mm(2.2) for f in b.GetFootprints()): continue
        v=pcbnew.PCB_VIA(b); v.SetPosition(VECTOR2I(mm(x),mm(y))); v.SetWidth(mm(.6)); v.SetDrill(mm(.3)); v.SetNet(gnd); b.Add(v); n+=1
pcbnew.ZONE_FILLER(b).Fill(b.Zones()); pro=sys.argv[3][:-3]+'pro'; keep=open(pro).read() if os.path.exists(pro) else None
pcbnew.SaveBoard(sys.argv[3],b)
if keep: open(pro,'w').write(keep)  # saving replaces the design rules
print('stitching vias',n)
