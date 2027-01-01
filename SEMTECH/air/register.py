#!/usr/bin/env python3
"""register.py DB.CNF: fill the decoder tables lora_airplain_register and lora_airplain_operator
from tar1090-db (database of Mictronics): address -> registration, type and owner, callsign -> airline.
Owners are in the public data mostly for the USA; not for aircraft whose owner asked not to be shown. Run it once a day."""
import csv, gzip, io, json, re, subprocess, sys, tempfile, urllib.request
URL = 'https://github.com/wiedehopf/tar1090-db/raw/'
def load(p):
    return gzip.decompress(urllib.request.urlopen(urllib.request.Request(URL + p, headers={'User-Agent': 'Mozilla/5.0'}), timeout=60).read()).decode('utf-8', 'replace')
def clean(s, n): return re.sub(r'[^A-Za-z0-9 ./()&+-]', '', s).strip()[:n] or r'\N'
air = {}
for r in csv.reader(io.StringIO(load('csv/aircraft.csv.gz')), delimiter=';', quoting=csv.QUOTE_NONE):
    if len(r) < 5 or not re.fullmatch('[0-9A-Fa-f]{6}', r[0]): continue
    flags = r[3].ljust(4, '0')  # military, interesting, PIA, LADD
    hidden = '1' in flags[2:4]
    owner = ' '.join(r[6].replace('\\', ' ').split())[:230] if len(r) > 6 and not hidden else ''
    air[r[0].upper()] = (clean(r[1], 20), clean(r[4] or r[2], 40), int(hidden), owner or r'\N', int(flags[0] == '1'))
ops = {k: (clean(v['n'], 80), clean(v['c'], 40)) for k, v in json.loads(load('master/db/operators.js')).items() if re.fullmatch('[A-Z]{3}', k)}
if len(air) < 300000 or len(ops) < 1000: sys.exit(f'too little data: {len(air)} aircraft, {len(ops)} airlines; nothing changed')
q = ''
files = []
for table, rows in ('lora_airplain_register', air), ('lora_airplain_operator', ops):
    f = tempfile.NamedTemporaryFile('w', suffix='.tsv', encoding='utf-8'); files.append(f)
    for k, v in rows.items(): print(k, *v, sep='\t', file=f)
    f.flush()
    q += (f"DROP TABLE IF EXISTS {table}_new; CREATE TABLE {table}_new LIKE {table}; LOAD DATA LOCAL INFILE '{f.name}' INTO TABLE {table}_new CHARACTER SET utf8mb4;"
          f"DROP TABLE IF EXISTS {table}_old; RENAME TABLE {table} TO {table}_old, {table}_new TO {table}; DROP TABLE {table}_old;")
subprocess.run(['mariadb', f'--defaults-file={sys.argv[1]}', '--local-infile=1', 'wagodb'], input=q, text=True, check=True)
print(len(air), 'aircraft,', len(ops), 'airlines')
