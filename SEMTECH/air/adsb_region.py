#!/usr/bin/env python3
"""All flights over a region, day by day, from the public archive of adsb.lol. Needs only Python 3.9 or later.

  adsb_region.py --box 47.3 50.0 7.5 13.8 --from 2026-01-01 --to 2026-01-31 --out flights/     (south north west east)

The archive (github.com/adsblol/globe_history_YEAR, since 2023) has one tar of the whole world per UTC day, 1 to 4 GB,
sorted by aircraft: there is no selection by place before the download. This program reads the tar as a stream and keeps
only the flights over the box; nothing else reaches the disk. A day takes one to three minutes on a line with 250 Mbit/s.
Result: one DAY.csv per day. Days that are there already are not read again, so the program can be stopped and repeated.

One row per flight: at least 3 reports in the box while flying; 30 minutes without a report begin a new flight.
  military   1: marked as military in the database of the archive
  mlat       1: the aircraft never sent its position, the network calculated it (many military aircraft)
  continued  1: goes on from the day before (archive days end at midnight UTC); leave these out when counting flights
Callsign and registration stay empty if the owner asked not to be shown (LADD, PIA). Some heights in the data are wrong.

The data: adsb.lol, Open Database License (ODbL) 1.0. Name the source when you publish results.
"""
import argparse, csv, datetime as D, gzip, json, os, re, sys, tarfile, time, urllib.error, urllib.request
from concurrent.futures import ProcessPoolExecutor
from functools import partial

GAP = 1800
COLUMNS = ['address', 'callsign', 'registration', 'type', 'category', 'military', 'mlat', 'first_utc', 'last_utc', 'lat_first', 'lon_first',
           'lat_last', 'lon_last', 'alt_min_m', 'alt_max_m', 'continued']
AGENT = {'User-Agent': 'adsb-region'}

class Parts:
    """The parts of a release, one after the other, as one file. A broken connection continues where it stopped."""
    def __init__(self, parts, rate): self.parts, self.rate, self.r, self.pos = list(parts), rate, None, 0
    def read(self, n):
        fails = 0
        while self.parts:
            url, size = self.parts[0]
            if self.pos >= size: self.parts.pop(0); self.r = None; self.pos = 0; continue
            try:
                t = time.time()
                if self.r is None:
                    self.r = urllib.request.urlopen(urllib.request.Request(url, headers={'Range': f'bytes={self.pos}-', **AGENT}), timeout=60)
                    if self.pos and self.r.status != 206: raise OSError('no ranges')
                b = self.r.read(n)
                if not b: raise OSError('connection closed')
                self.pos += len(b)
                if self.rate: time.sleep(max(0, len(b) / self.rate / 1e6 - (time.time() - t)))
                return b
            except OSError as e:
                fails += 1; self.r = None
                if fails > 8: raise
                print('again:', e, file=sys.stderr); time.sleep(5 * fails)
        return b''

def release(day):
    """Addresses and sizes of the parts; None: not in the archive. The last days of a year can be in the next year's archive."""
    for year in (day.year, day.year + 1):
        url = f'https://api.github.com/repos/adsblol/globe_history_{year}/releases/tags/v{day:%Y.%m.%d}-planes-readsb-prod-0'
        while True:
            try: assets = json.load(urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=30))['assets']; break
            except urllib.error.HTTPError as e:
                if e.code == 404: assets = []; break
                if e.code not in (403, 429): raise
                print('GitHub allows 60 questions an hour, waiting 10 minutes', file=sys.stderr); time.sleep(600)
        parts = sorted((a['name'], a['browser_download_url'], a['size']) for a in assets if '.tar' in a['name'] and a['state'] == 'uploaded')
        if parts: return [p[1:] for p in parts]

def flights(data, box):
    """The flights of one aircraft over the box."""
    if data[:2] == b'\x1f\x8b': data = gzip.decompress(data)
    d = json.loads(data); t0 = d['timestamp']; south, north, west, east = box; runs = []; call = category = ''
    for p in d.get('trace', []):  # seconds, lat, lon, feet or "ground", knots, track, flags, climb, more, kind of position, height by satellite
        more = p[8] if len(p) > 8 and isinstance(p[8], dict) else {}
        c = str(more.get('flight') or '').strip(); call = c if re.fullmatch('[A-Z0-9]{2,8}', c) else call
        category = more.get('category') or category
        lat, lon = p[1], p[2]
        if lat is None or lon is None or p[3] in ('ground', None) or (p[4] or 0) * 1.852 <= 20: continue
        if not (south <= lat <= north and (west <= lon <= east if west <= east else lon >= west or lon <= east)): continue
        t = t0 + p[0]; alt = round((p[10] if len(p) > 10 and p[10] is not None else p[3]) * 0.3048); mlat = len(p) > 9 and p[9] == 'mlat'
        if not runs or t - runs[-1]['last'] > GAP: runs.append(dict(first=t, a=(lat, lon), call='', low=alt, high=alt, mlat=True, n=0))
        r = runs[-1]
        r.update(last=t, b=(lat, lon), call=r['call'] or call, low=min(r['low'], alt), high=max(r['high'], alt), mlat=r['mlat'] and mlat, n=r['n'] + 1)
    flags = d.get('dbFlags') or 0; hidden = flags & 12
    return [[d['icao'].upper(), '' if hidden else r['call'], '' if hidden else d.get('r') or '', d.get('t') or '', category, flags & 1, int(r['mlat']),
             round(r['first']), round(r['last']), *(f'{x:.3f}' for x in r['a'] + r['b']), r['low'], r['high']] for r in runs if r['n'] >= 3]

def read(day, parts, box, workers, rate):
    rows, files, batch = [], 0, []
    with ProcessPoolExecutor(workers) as pool, tarfile.open(fileobj=Parts(parts, rate), mode='r|', bufsize=1 << 20) as tar:
        def flush():
            for r in pool.map(partial(flights, box=box), batch, chunksize=16): rows.extend(r)
            batch.clear()
        for m in tar:
            if m.isfile() and '/trace_full_' in m.name:
                batch.append(tar.extractfile(m).read()); files += 1
                if len(batch) >= 2000: flush()
        flush()
    if files < 5000: raise RuntimeError(f'only {files} aircraft, archive incomplete')
    return rows, files

def utc(t): return D.datetime.fromtimestamp(t, D.timezone.utc).strftime('%Y-%m-%d %H:%M:%S')

def before(path):
    """Last report of each aircraft on the day before, to find flights over midnight."""
    last = {}
    if os.path.exists(path):
        for r in csv.DictReader(open(path, newline='')):
            t = D.datetime.fromisoformat(r['last_utc'] + '+00:00').timestamp(); last[r['address']] = max(t, last.get(r['address'], 0))
    return last

def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument('--box', nargs=4, type=float, required=True, metavar=('SOUTH', 'NORTH', 'WEST', 'EAST'), help='degrees')
    a.add_argument('--from', dest='first', type=D.date.fromisoformat, required=True, metavar='DAY')
    a.add_argument('--to', dest='last', type=D.date.fromisoformat, required=True, metavar='DAY')
    a.add_argument('--out', default='.', help='directory for the CSV files')
    a.add_argument('--workers', type=int, default=max(1, (os.cpu_count() or 2) // 2))
    a.add_argument('--rate', type=float, default=0, help='at most this many MB/s, to leave room on the line; 0: no limit')
    o = a.parse_args()
    if not (-90 <= o.box[0] < o.box[1] <= 90 and all(-180 <= x <= 180 for x in o.box[2:])): a.error('the order is south north west east')
    os.makedirs(o.out, exist_ok=True); day, missing = o.first, []
    while day <= o.last:
        path = os.path.join(o.out, f'{day}.csv'); start = time.time()
        if not os.path.exists(path):
            try:
                parts = release(day)
                if not parts: raise RuntimeError('not in the archive')
                rows, files = read(day, parts, o.box, o.workers, o.rate)
                last = before(os.path.join(o.out, f'{day - D.timedelta(1)}.csv')); rows.sort(key=lambda r: (r[7], r[0]))
                midnight = D.datetime(day.year, day.month, day.day, tzinfo=D.timezone.utc).timestamp()
                with open(path + '.part', 'w', newline='') as f:
                    w = csv.writer(f); w.writerow(COLUMNS)
                    for r in rows: w.writerow(r[:7] + [utc(r[7]), utc(r[8])] + r[9:] + [int(r[7] < midnight + GAP and r[7] - last.get(r[0], 0) <= GAP)])
                os.replace(path + '.part', path)
                print(day, files, 'aircraft in the world,', len(rows), 'flights over the box,', sum(r[5] for r in rows), 'military,', round(time.time() - start), 's', flush=True)
            except Exception as e: missing.append(str(day)); print(day, 'failed:', str(e)[:200], file=sys.stderr, flush=True)
        day += D.timedelta(1)
    if missing: sys.exit('missing, run again later: ' + ' '.join(missing))

if __name__ == '__main__': main()
