#!/usr/bin/env python3
"""Compares the netlist of the schematic with the board, pin by pin, and runs the KiCad rule check (ERC)."""
import re,json,subprocess,tempfile,pcbnew,os,sys
os.chdir(os.path.dirname(os.path.abspath(__file__))); d=tempfile.mkdtemp(); f='s31-sim-board.kicad_sch'
run=lambda *a:subprocess.run(['kicad-cli','sch',*a,f],check=True,stdout=subprocess.DEVNULL)
run('export','netlist','--format','kicadsexpr','-o',d+'/n'); run('erc','--severity-all','--format','json','-o',d+'/e')
S={}
for part in re.split(r'\(net\s+\(code',open(d+'/n').read())[1:]:
    name=re.search(r'\(name "([^"]*)"',part)[1]
    for k in re.findall(r'\(node\s+\(ref "([^"]+)"\)\s+\(pin "([^"]+)"',part): S[k]='' if name.startswith('unconnected') else name
B={(f.GetReference(),p.GetNumber()):p.GetNetname() for f in pcbnew.LoadBoard('s31-sim-board.kicad_pcb').GetFootprints() for p in f.Pads() if p.GetNumber()}
bad=[(k,B.get(k),S.get(k)) for k in sorted(set(B)|set(S)) if B.get(k)!=S.get(k)]
erc=[(v['severity'],v['type'],[i['description'] for i in v['items']]) for s in json.load(open(d+'/e'))['sheets'] for v in s['violations']]
print(len(B),'pins on the board,',len(S),'in the schematic,',len(bad),'different; ERC messages:',len(erc)); print(*bad[:20],*erc[:20],sep='\n'); sys.exit(bool(bad or erc))
