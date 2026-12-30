"""live.py PORT VERSION LOG: record a run and say at once what happens. Exit 0 good, 1 failed."""
import re, serial, sys, time
port, n, log = sys.argv[1:]
s = serial.Serial(); s.port = port; s.baudrate = 115200; s.timeout = .2; s.rts = False; s.dtr = False; s.open()
s.rts = True; time.sleep(.1); s.rts = False
o = open(log, 'wb', buffering=0); buf = b''; t0 = last = time.time(); fails = 0; linked = None; phase = 'PAIR'; stop = None; why = ''
def say(x): print(f"{time.time()-t0:6.1f}s [{n} {phase}] {x}", flush=True)
hide = lambda l: re.sub(r"(?i)([0-9a-f]{2}:){5}[0-9a-f]{2}", "XX", re.sub(r"LS_BT_Speaker\w+", "speaker", l))[:230]
while True:
    d = s.read(4096); o.write(d); buf += d
    if d: last = time.time()
    while b'\n' in buf:
        l, buf = buf.split(b'\n', 1); l = l.decode(errors='replace').strip()
        if 'test: version' in l and f'version {n},' not in l: why = 'wrong version on the board'; stop = time.time()
        if 'test: version' in l: phase = 'RECONNECT' if 'RECONNECT' in l else 'PAIR'; fails = 0
        if re.search(r"^test:|sentence: (try|connect|said|stopped|start|end|state)|connection ended|unanswered|did not open|not encrypted|refused|panic|assert|abort\(", l): say(hide(l))
        if re.search(r"Guru|panic|assert failed|abort\(", l): why = 'crash'; stop = time.time() + 2
        if 'page 2 of 3 unanswered' in l and phase == 'PAIR': say('NO ANSWER in 9 s: the speaker is not reachable'); why = 'speaker not reachable, says nothing about the version'; stop = time.time()
        if 'state: pairing' in l: linked = time.time()
        if 'state: connected' in l:
            say(f'CONNECTED, {time.time()-linked:.1f}s after the speaker answered' if linked else 'CONNECTED'); linked = None
        m = re.search(r"try \d+: (\S+)", l)
        if m and m[1] != 'ESP_OK':
            fails += 1
            if fails == (2 if phase == 'PAIR' else 4): why = 'tries failed'; stop = time.time() + 3   # the diagnosis follows at once
        if 'stopped: state' in l: why = 'stream broke'
        if 'sentence: end' in l and not stop: stop = time.time()
    if linked and time.time() - linked > 9:
        say('NO AUDIO CHANNEL 9 s after the speaker answered: failed'); linked = None; why = 'no audio channel in 9 s'; stop = time.time() + 8   # the diagnosis comes at 12 s
    if time.time() - last > 45: why = 'board silent for 45 s'; break
    if time.time() - t0 > 300: why = 'too long'; break
    if stop and time.time() >= stop: break
say('RESULT: ' + ('FAILED, ' + why if why else 'ok'))
sys.exit(bool(why))
