#!/usr/bin/env python3
"""From the archive of adsb.lol: military, government and civil flights over southern Germany.
Sample, one Wednesday a month:  military_sample.py YYYY-MM YYYY-MM   (from, to)   -> ~/air/military/DAY.json
Every day, each flight over southern Germany into lora_airplain_south:  military_sample.py all YYYY-MM-DD YYYY-MM-DD
Days are UTC days. A day that is already there is not read again.
The flights within 100 km go into lora_airplain_flight and those within 25 km into lora_airplain_report, both with archive=1,
the sums into lora_airplain_sample and lora_airplain_sample_aircraft.  military_sample.py store  only repeats this."""
import datetime as D, gzip, json, math, os, re, subprocess, sys, tarfile, time, urllib.error
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import archive as A

DIR = os.path.expanduser('~/air/military')
SOUTH = (47.3, 50.0, 7.5, 13.8)   # latitude, longitude: Bavaria and Baden-Wuerttemberg, with edges of the neighbours
GAP = 1800

def regions(lat, lon):
    r = []
    if SOUTH[0] <= lat <= SOUTH[1] and SOUTH[2] <= lon <= SOUTH[3]: r.append('south')
    if math.hypot((lon - A.HOME[1]) * A.KX, (lat - A.HOME[0]) * 111.2) <= 100: r.append('lenggries')
    return r

def count(data):
    """Flights of one aircraft: {region|signal|height: number}. A flight: at least 3 reports, no gap over 30 minutes.
    signal: adsb = position sent by the aircraft, any = also calculated by the network (MLAT); height: all, high = over 3000 m."""
    if data[:2] == b'\x1f\x8b': data = gzip.decompress(data)
    d = json.loads(data); t0 = d['timestamp']; runs = {}; n = Counter(); pts = []; info = []; category = ''; call = None; south = []
    for p in d.get('trace', []):
        if len(p) > 8 and isinstance(p[8], dict):
            c = str(p[8].get('flight') or '').strip(); call = c if re.fullmatch('[A-Z0-9]{2,8}', c) else call
            category = p[8].get('category') or category
        if p[1] is None or p[2] is None or p[3] in ('ground', None) or (p[4] or 0) * 1.852 <= 20: continue
        x, y = (p[2] - A.HOME[1]) * A.KX, (p[1] - A.HOME[0]) * 111.2
        if math.hypot(x, y) <= 115:
            more = p[8] if len(p) > 8 and isinstance(p[8], dict) else {}
            pts.append([t0 + p[0], x, y, p[5]])
            feet = p[10] if len(p) > 10 and p[10] is not None else p[3]
            info.append((t0 + p[0], feet * 0.3048, str(p[9] or '') if len(p) > 9 else '', str(more.get('flight') or '').strip()))
        rs = regions(p[1], p[2])
        if not rs: continue
        if 'south' in rs:
            T = t0 + p[0]; alt = round((p[10] if len(p) > 10 and p[10] is not None else p[3]) * 0.3048); km = math.hypot(x, y)
            ml = len(p) > 9 and str(p[9] or '') == 'mlat'
            if not south or T - south[-1]['e'] > GAP: south.append(dict(c=call, b=T, e=T, lat=p[1], lon=p[2], lat2=p[1], lon2=p[2], lo=alt, hi=alt, km=km, mlat=ml, n=0))
            f = south[-1]; f.update(c=f['c'] or call, e=T, lat2=p[1], lon2=p[2], lo=min(f['lo'], alt), hi=max(f['hi'], alt), km=min(f['km'], km), mlat=f['mlat'] and ml, n=f['n'] + 1)
        t = t0 + p[0]; kind = str(p[9] or '') if len(p) > 9 else ''
        keys = [(r, s, h) for r in rs for s in (['any', 'adsb'] if kind.startswith('adsb') else ['any']) for h in (['all', 'high'] if p[3] > 9843 else ['all'])]
        for k in keys:
            last, c = runs.get(k, (None, 0))
            c = 1 if last is None or t - last > GAP else c + 1
            runs[k] = (t, c)
            if c == 3: n['|'.join(k)] += 1
    if not (n or pts) or len(d['icao']) != 6: return None
    hidden = (d.get('dbFlags') or 0) & 12
    return d['icao'].upper(), dict(n), *near(pts, info, KINDS.get(category), hidden), \
        [[None if hidden else f['c'], KINDS.get(category), int(f['mlat']), round(f['b']), round(f['e']), round(f['lat'], 3), round(f['lon'], 3), round(f['lat2'], 3), round(f['lon2'], 3), f['lo'], f['hi'], round(f['km'], 2)] for f in south if f['n'] >= 3]

KINDS = {'A1': 'aeroplane', 'A2': 'jet', 'A3': 'jet', 'A4': 'jet', 'A5': 'jet', 'A6': 'jet', 'A7': 'helicopter', 'B1': 'glider', 'B2': 'balloon', 'B3': 'skydiver', 'B4': 'paraglider', 'B6': 'drone'}

def near(pts, info, kind, hidden):
    """Rows for lora_airplain_flight (100 km) and lora_airplain_report (25 km, only positions sent by the aircraft)."""
    far, close = [], []
    for _, first, last, t, km, _, dir_ in A.flights([{0: pts}], 0, 1e12, 100) if pts else []:
        of = [i for i, p in zip(info, pts) if first <= i[0] <= last and math.hypot(p[1], p[2]) <= 100]
        if len(of) < 3: continue  # single reports are often wrong places
        call = next((i[3] for i in of if re.fullmatch('[A-Z0-9]{2,8}', i[3])), None)
        far.append([None if hidden else call, kind, round(first), round(last), round(t), round(km, 2), round(min(of, key=lambda i: abs(i[0] - t))[1]), round(dir_) % 360, int(all(i[2] == 'mlat' for i in of))])
    own = [p for p, i in zip(pts, info) if i[2].startswith('adsb')]
    for _, first, last, t, km, track, dir_ in A.flights([{0: own}], 0, 1e12, 25) if own else []:
        close.append([round(first), round(last), round(km, 2), None if track is None else round(track), round(dir_)])
    return far, close

def classes():
    """Same rule as in the service: country of a military aircraft, XS for governments."""
    rng = [(int(a), int(b), c, m == '1') for a, b, c, m in A.sql('SELECT first, last, country, military FROM lora_airplain_military_range')]
    reg = dict(A.sql("SELECT address, COALESCE(registration,'') FROM lora_airplain_register WHERE military=1"))
    def f(icao):
        i = int(icao, 16)
        for a, b, c, m in rng:
            if m and a <= i <= b: return c
        if icao not in reg: return None
        if re.fullmatch(r'[A-Z0-9]{1,2}-[A-Z]{3,4}|RA-[0-9]+', reg[icao]): return 'XS'
        return next((c for a, b, c, m in rng if not m and a <= i <= b), 'ZZ')
    return f

def read(day, parts, cls):
    t = time.time(); tar = tarfile.open(fileobj=A.Parts(parts), mode='r|', bufsize=1 << 20); files = 0; groups = {}; mil = {}; far = []; close = []; south = []
    with ProcessPoolExecutor(10) as pool:
        batch = []
        def flush():
            for r in pool.map(count, batch, chunksize=16):
                if not r: continue
                c = cls(r[0]); g = 'civil' if c is None else 'government' if c == 'XS' else 'military'
                groups.setdefault(g, Counter()).update(r[1])
                if c and r[1]: mil[r[0]] = [c, r[1]]
                far.extend([r[0], c, *f] for f in r[2]); close.extend([r[0], *f] for f in r[3]); south.extend([r[0], c, *f] for f in r[4])
            batch.clear()
        for m in tar:
            if m.isfile() and '/trace_full_' in m.name and '~' not in m.name:
                batch.append(tar.extractfile(m).read()); files += 1
                if len(batch) >= 2000: flush()
        flush()
    if files < 5000: raise RuntimeError(f'only {files} aircraft')
    out = dict(day=day, files=files, gb=round(sum(p[1] for p in parts) / 1e9, 2), groups=groups, aircraft=mil)
    json.dump(dict(flight=far, report=close, south=south), open(f'{DIR}/{day}.flights.json', 'w'))
    json.dump(out, open(f'{DIR}/{day}.part', 'w')); os.rename(f'{DIR}/{day}.part', f'{DIR}/{day}.json')
    g = lambda x, k='south|any|all': groups.get(x, {}).get(k, 0)
    print(day, f'{out["gb"]} GB', files, 'aircraft; south: civil', g('civil'), 'military', g('military'), 'government', g('government'), f'{time.time() - t:.0f} s', flush=True)

def all_south(day): return day[:4] == '2026'

def have(day):
    """Read and complete; files from before the single flights over southern Germany do not count for 2026."""
    f = f'{DIR}/{day}.flights.json'
    return os.path.exists(f'{DIR}/{day}.json') and os.path.exists(f) and (not all_south(day) or 'south' in json.load(open(f)))

def every_day(first, last):
    """Each day; what fails is tried again by the next call. Answers whether nothing is missing."""
    day, end, missing = D.date.fromisoformat(first), D.date.fromisoformat(last), []
    while day <= end:
        d = str(day); day += D.timedelta(1)
        if have(d): continue
        for turn in range(8):
            try:
                parts = A.release(d)
                if parts: read(d, parts, classes()); store_flights(d)
                else: missing.append(d); print(d, 'not in the archive', flush=True)
                break
            except urllib.error.HTTPError as e:
                if e.code not in (403, 429): missing.append(d); print(d, 'failed:', e, flush=True); break
                print(d, 'GitHub allows 60 questions an hour, waiting', flush=True); time.sleep(600)
            except Exception as e: missing.append(d); print(d, 'failed:', repr(e)[:200], flush=True); break
        else: missing.append(d)
    store(); print('missing:', missing, flush=True)
    return not missing

def store_flights(day):
    """Single flights of one UTC day; can be repeated."""
    d = json.load(open(f'{DIR}/{day}.flights.json')); start = int(D.datetime.fromisoformat(day + 'T00:00+00:00').timestamp())
    s = lambda v: 'NULL' if v is None else f"'{v}'"; n = lambda v: 'NULL' if v is None else str(v); u = lambda t: f'FROM_UNIXTIME({int(t)})'
    hour = f'{u(start)} AND {u(start + 86399)}'
    for a, c, call, kind, *_ in d['flight']:
        if not re.fullmatch('[0-9A-F]{6}', a) or not re.fullmatch('[A-Z]{2}', c or 'ZZ') or not re.fullmatch('[A-Z0-9]{2,8}', call or 'ZZ'): raise ValueError(f'{day}: {a} {c} {call}')
    q = ['START TRANSACTION;', f'DELETE FROM lora_airplain_flight WHERE archive=1 AND min_at BETWEEN {hour};', f'DELETE FROM lora_airplain_report WHERE archive=1 AND first_at BETWEEN {hour};']
    far = [f"('{a}',{s(call)},{s(kind)},{u(b)},{u(e)},{u(t)},{km},{alt},{dir_},{s(c)},{mlat},1)" for a, c, call, kind, b, e, t, km, alt, dir_, mlat in d['flight']]
    close = [f"('{y}','{a}',{u(b)},{u(e)},{km},{n(track)},{dir_},1)" for a, b, e, km, track, dir_ in d['report'] if re.fullmatch('[0-9A-F]{6}', a) for y in ('ADS-B', 'ALL')]
    if far: q.append('INSERT INTO lora_airplain_flight (address,flight,kind,first_at,last_at,min_at,min_km,min_alt_m,min_dir_deg,military,mlat,archive) VALUES ' + ',\n'.join(far) + ';')
    if close: q.append('INSERT INTO lora_airplain_report (system,address,first_at,last_at,min_km,track_deg,dir_deg,archive) VALUES ' + ',\n'.join(close) + ';')
    if all_south(day):
        rows = []
        for a, c, call, kind, mlat, b, e, *rest in d['south']:
            if not re.fullmatch('[0-9A-F]{6}', a) or not re.fullmatch('[A-Z]{2}', c or 'ZZ') or not re.fullmatch('[A-Z0-9]{2,8}', call or 'ZZ'): raise ValueError(f'{day}: {a} {c} {call}')
            rows.append(f"('{day}','{a}',{s(call)},{s(kind)},{s(c)},{mlat},{u(b)},{u(e)},{','.join(str(float(x)) for x in rest)})")
        q.append(f"DELETE FROM lora_airplain_south WHERE day='{day}';")
        for i in range(0, len(rows), 2000): q.append('INSERT INTO lora_airplain_south (day,address,flight,kind,military,mlat,first_at,last_at,lat_first,lon_first,lat_last,lon_last,alt_min_m,alt_max_m,min_km) VALUES ' + ',\n'.join(rows[i:i + 2000]) + ';')
        q.append(f"UPDATE lora_airplain_south f JOIN lora_airplain_register r USING(address) SET f.flight=NULL WHERE f.day='{day}' AND r.hidden=1;")
        for t in (start, start + 86400):  # flights over midnight UTC are in two days of the archive
            q.append(f"UPDATE lora_airplain_south f JOIN lora_airplain_south g ON g.address=f.address AND g.day=f.day - INTERVAL 1 DAY AND g.last_at >= f.first_at - INTERVAL 30 MINUTE SET f.part=1 WHERE f.first_at BETWEEN {u(t)} AND {u(t + 1800)} AND f.day='{D.datetime.fromtimestamp(t, D.timezone.utc).date()}';")
    # As in the service: names only if the owner allows it
    q.append(f'UPDATE lora_airplain_flight f JOIN lora_airplain_register r ON r.address=CONVERT(f.address USING ascii) SET f.name=IF(hidden=0,r.registration,NULL), f.model=IF(hidden=0,r.model,NULL), f.flight=IF(hidden=0,f.flight,NULL) WHERE f.archive=1 AND f.min_at BETWEEN {hour};')
    A.sql('\n'.join(q + ['COMMIT;'])); print(day, 'stored', len(far), 'flights within 100 km,', len(d['report']), 'within 25 km,', len(d['south']) if all_south(day) else 'not', 'over southern Germany', flush=True)

def store():
    """All days into the database; can be repeated, each day is replaced."""
    groups, aircraft, days = [], [], []
    def row(n, r): return ','.join(str(int(n.get(f'{r}|{k}', 0))) for k in ('any|all', 'any|high', 'adsb|all', 'adsb|high'))
    for f in sorted(os.listdir(DIR)):
        if not re.fullmatch(r'\d{4}-\d\d-\d\d\.json', f): continue
        d = json.load(open(f'{DIR}/{f}')); day = f[:10]; days.append(f"'{day}'")
        for r in ('south', 'lenggries'):
            groups += [f"('{day}','{r}','{g}',{row(d['groups'].get(g, {}), r)})" for g in ('civil', 'military', 'government')]
            for a, (c, n) in d['aircraft'].items():
                if not re.fullmatch('[0-9A-F]{6}', a) or not re.fullmatch('[A-Z]{2}', c): raise ValueError(f'{day}: {a} {c}')
                if n.get(f'{r}|any|all'): aircraft.append(f"('{day}','{r}','{a}','{c}',{row(n, r)})")
    if not days: return
    q = 'START TRANSACTION;\n'
    for t, rows in (('lora_airplain_sample', groups), ('lora_airplain_sample_aircraft', aircraft)):
        q += f"DELETE FROM {t} WHERE day IN ({','.join(days)});\n"
        if rows: q += f'INSERT INTO {t} VALUES\n' + ',\n'.join(rows) + ';\n'
    A.sql(q + 'COMMIT;')
    print('stored', len(days), 'days,', len(groups), 'groups,', len(aircraft), 'aircraft', flush=True)

if __name__ == '__main__':
    if sys.argv[1:] == ['store']:
        for f in sorted(os.listdir(DIR)):
            if f.endswith('.flights.json'): store_flights(f[:10])
        store(); sys.exit()
    os.makedirs(DIR, exist_ok=True); cls = classes()
    if sys.argv[1] == 'all':
        # The timer stops when all is there, or on 1 February 2027: then the archive has gaps
        if every_day(*sys.argv[2:4]) or D.date.today() >= D.date(2027, 2, 1): subprocess.run(['systemctl', '--user', 'disable', '--now', 'air-2026.timer'])
        sys.exit()
    (y, m), end = map(int, sys.argv[1].split('-')), tuple(map(int, sys.argv[2].split('-')))
    while (y, m) <= end:
        first = D.date(y, m, 1); wed = first + D.timedelta((2 - first.weekday()) % 7 + 7)  # the second Wednesday
        for day in (str(wed), str(wed + D.timedelta(7)), str(wed + D.timedelta(14))):
            if have(day): break
            try:
                parts = A.release(day)
                if parts: read(day, parts, cls); store_flights(day); break
                print(day, 'not in the archive', flush=True)
            except Exception as e: print(day, 'failed:', repr(e)[:200], flush=True)
        y, m = (y, m + 1) if m < 12 else (y + 1, 1)
    store()
