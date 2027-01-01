#!/usr/bin/env python3
"""One-time job: flights of 2026-12-31 and directions of flight of 2027-01-01 from the archive of adsb.lol.

The archive (github.com/adsblol/globe_history_*, ODbL) has one release of some GB per UTC day, often published days late.
It is read as a stream; only points near the receiver are kept in ~/air/archive/. Run by air-archive.timer until
both days are done; the timer then switches itself off.  archive.py check: only list the flights of stored days.
"""
import datetime as D, gzip, json, math, os, subprocess, sys, tarfile, time, urllib.error, urllib.request
from concurrent.futures import ProcessPoolExecutor
from zoneinfo import ZoneInfo

DIR = os.path.expanduser('~/air/archive'); CNF = os.path.expanduser('~/air/db.cnf'); TZ = ZoneInfo('Europe/Berlin')
KM = 25; GAP = 1800
HOME = tuple(float(x) for x in next(l for l in open('/etc/default/air') if l.startswith('AIR_HOME=')).split('=', 1)[1].strip().strip('"').split(','))
KX = 111.32 * math.cos(math.radians(HOME[0]))

def sql(q):
    r = subprocess.run(['mariadb', f'--defaults-file={CNF}', '-N', '-B', 'wagodb'], input=q, text=True, capture_output=True)
    if r.returncode: raise RuntimeError(r.stderr)
    return [l.split('\t') for l in r.stdout.splitlines()]

def near(data):
    """Points of one aircraft within 40 km, sent by itself on 1090 MHz and in flight: [time, x, y, track]."""
    if data[:2] == b'\x1f\x8b': data = gzip.decompress(data)
    d = json.loads(data); t0 = d['timestamp']; v = []
    for p in d.get('trace', []):
        if p[1] is None or p[2] is None or p[3] == 'ground' or (p[4] or 0) * 1.852 <= 20 or not str(p[9] or '').startswith('adsb'): continue
        x, y = (p[2] - HOME[1]) * KX, (p[1] - HOME[0]) * 111.2
        if math.hypot(x, y) <= 40: v.append([round(t0 + p[0], 1), round(x, 3), round(y, 3), p[5]])
    return (d['icao'].upper(), v) if v and len(d['icao']) == 6 else None

class Parts:
    """The parts of a release, one after the other, as one file. A broken connection continues where it stopped."""
    def __init__(self, parts): self.parts, self.r, self.pos = list(parts), None, 0
    def read(self, n):
        fails = 0
        while self.parts:
            url, size = self.parts[0]
            if self.pos >= size: self.parts.pop(0); self.r = None; self.pos = 0; continue
            try:
                if self.r is None:
                    self.r = urllib.request.urlopen(urllib.request.Request(url, headers={'Range': f'bytes={self.pos}-', 'User-Agent': 'archive-reader'}), timeout=60)
                    if self.pos and self.r.status != 206: raise OSError('no ranges')
                b = self.r.read(n)
                if b:
                    self.pos += len(b)
                    if 7 <= D.datetime.now(TZ).hour < 23: time.sleep(len(b) / 40e6)  # by day, leave room on the line for others: at most about 20 MB/s
                    return b
                raise OSError('connection closed')
            except OSError as e:
                fails += 1; self.r = None
                if fails > 8: raise
                print('again:', e, flush=True); time.sleep(5 * fails)
        return b''

def release(day):
    for year in dict.fromkeys((day[:4], str(int(day[:4]) + 1))):
        u = f'https://api.github.com/repos/adsblol/globe_history_{year}/releases/tags/v{day.replace("-", ".")}-planes-readsb-prod-0'
        try: a = json.load(urllib.request.urlopen(urllib.request.Request(u, headers={'User-Agent': 'archive-reader'}), timeout=30))['assets']
        except urllib.error.HTTPError as e:
            if e.code == 404: continue
            raise
        a = sorted((x['name'], x['browser_download_url'], x['size']) for x in a if '.tar' in x['name'] and x['state'] == 'uploaded')
        if a: return [x[1:] for x in a]

def points(day):
    """Stored points of a UTC day; fetched when the archive has it. None: not published yet."""
    f = f'{DIR}/points-{day}.json'
    if os.path.exists(f): return json.load(open(f))
    parts = release(day)
    if not parts: return print(day, 'not in the archive yet')
    print(day, 'reading', round(sum(p[1] for p in parts) / 1e9, 2), 'GB', flush=True)
    out, files = {}, 0
    with ProcessPoolExecutor(8) as pool:
        batch = []
        def flush():
            for r in pool.map(near, batch, chunksize=16):
                if r: out.setdefault(r[0], []).extend(r[1])
            batch.clear()
        tar = tarfile.open(fileobj=Parts(parts), mode='r|', bufsize=1 << 20)
        for m in tar:
            if m.isfile() and '/trace_full_' in m.name and '~' not in m.name:
                batch.append(tar.extractfile(m).read())
                files += 1
                if len(batch) >= 2000: flush()
        flush()
    if files < 20000: raise RuntimeError(f'{day}: only {files} aircraft, archive incomplete')
    json.dump(out, open(f + '.part', 'w')); os.rename(f + '.part', f)
    print(day, files, 'aircraft,', len(out), 'of them near', flush=True)
    return out

def flights(days, start, end, km=KM):
    """Flights within km whose closest point is between start and end: (address, first, last, closest, km, track, direction)."""
    all_, v = {}, []
    for d in days:
        for a, p in d.items(): all_.setdefault(a, []).extend(p)
    for a, p in all_.items():
        p.sort(); q = [(t, x, y, k, True) for t, x, y, k in p]
        for (t, x, y, k), (u, z, w, _) in zip(p, p[1:]):  # closest point on the line between two reports
            dx, dy = z - x, w - y
            if 0 < u - t <= 90 and (dx or dy):
                s = -(x * dx + y * dy) / (dx * dx + dy * dy)
                if 0 < s < 1: q.append((t + s * (u - t), x + s * dx, y + s * dy, k, False))
        q = sorted((c for c in q if math.hypot(c[1], c[2]) <= km), key=lambda c: c[0]); g = []
        for c in q:
            if g and c[0] - g[-1][-1][0] <= GAP: g[-1].append(c)
            else: g.append([c])
        for f in g:
            c = min(f, key=lambda c: math.hypot(c[1], c[2]))
            if start <= c[0] < end: v.append((a, f[0][0], f[-1][0], c[0], math.hypot(c[1], c[2]), c[3], math.degrees(math.atan2(c[1], c[2])) % 360))
    return v

def local(t): return D.datetime.fromtimestamp(t, TZ).strftime('%Y-%m-%d %H:%M:%S')
def day(y, m, d): return D.datetime(y, m, d, tzinfo=TZ).timestamp()
def done(name): return os.path.exists(f'{DIR}/done-{name}')

def dec31(a, b):
    """Add the flights of 31 December; those that we stored ourselves get their direction and times."""
    v = flights([a, b], day(2026, 12, 31), day(2027, 1, 1)); q = ['START TRANSACTION;']; new = known = 0
    ours = sql("SELECT id, system, address, UNIX_TIMESTAMP(first_at), UNIX_TIMESTAMP(last_at) FROM lora_airplain_report WHERE archive = 0 AND first_at >= '2026-12-31' AND first_at < '2027-01-01'")
    for f in v:
        track = 'NULL' if f[5] is None else f'{f[5]:.0f}'
        for s in ('ADS-B', 'ALL'):
            o = [r for r in ours if r[1] == s and r[2] == f[0] and float(r[3]) - GAP <= f[2] and float(r[4]) + GAP >= f[1]]
            first = max(f[1], day(2026, 12, 31))  # the time of the first report decides the month
            if o: known += 1; q.append(f"UPDATE lora_airplain_report SET first_at='{local(first)}', last_at='{local(f[2])}', track_deg=COALESCE(track_deg,{track}) WHERE id={o[0][0]};")
            else: new += 1; q.append(f"INSERT INTO lora_airplain_report (system,address,first_at,last_at,min_km,track_deg,dir_deg) VALUES ('{s}','{f[0]}','{local(first)}','{local(f[2])}',{f[4]:.2f},{track},{f[6]:.0f});")
    sql('\n'.join(q + ['COMMIT;'])); print('31 December:', len(v), 'flights in the archive; rows new', new, 'known', known, 'ours before', len(ours))

def jan1(a, b):
    """Only the missing directions: the flights themselves are counted already."""
    by, q, off = {}, ['START TRANSACTION;'], []
    for f in flights([a, b], day(2027, 1, 1) - 600, day(2027, 1, 2)): by.setdefault(f[0], []).append(f)
    rows = sql("SELECT id, address, UNIX_TIMESTAMP(first_at), UNIX_TIMESTAMP(last_at), min_km FROM lora_airplain_report WHERE system IN ('ADS-B','ALL') AND track_deg IS NULL AND archive = 0 AND first_at >= '2027-01-01' AND first_at < '2027-01-02'")
    for i, a_, t, u, km in rows:
        c = [f for f in by.get(a_, []) if f[5] is not None and float(t) - 300 <= f[3] <= float(u) + 300]
        if c:
            f = min(c, key=lambda f: abs(f[3] - float(t))); off.append(abs(f[4] - float(km)))
            q.append(f'UPDATE lora_airplain_report SET track_deg={f[5]:.0f} WHERE id={i};')
    sql('\n'.join(q + ['COMMIT;'])); off.sort()
    print('1 January:', len(off), 'of', len(rows), 'directions found; median difference of the distance', off[len(off) // 2] if off else '-', 'km')

if __name__ == '__main__':
    os.makedirs(DIR, exist_ok=True)
    if sys.argv[1:] == ['check']:
        for f in sorted(os.listdir(DIR)):
            if f.startswith('points-') and f.endswith('.json'):
                d = D.datetime.fromisoformat(f[7:17] + 'T00:00+00:00').timestamp(); v = flights([json.load(open(f'{DIR}/{f}'))], d, d + 86400)
                n = [0] * 4
                for x in v:
                    if x[5] is not None: n[int((x[5] + 45) // 90) % 4] += 1
                print(f[7:17], 'UTC:', len(v), 'flights; north, east, south, west:', n)
        sys.exit()
    p30 = points('2026-12-30'); p31 = points('2026-12-31')
    if p30 and p31 and not done('dec31'): dec31(p30, p31); open(f'{DIR}/done-dec31', 'w').close()
    p01 = points('2027-01-01') if time.time() > day(2027, 1, 2) else None
    if p31 and p01 and not done('jan1'): jan1(p31, p01); open(f'{DIR}/done-jan1', 'w').close()
    if done('dec31') and done('jan1'): subprocess.run(['systemctl', '--user', 'disable', '--now', 'air-archive.timer'])
