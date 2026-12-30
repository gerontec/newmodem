"""Opening of Bach's Toccata in D minor (BWV 565), played by a small additive organ. Writes 44.1 kHz mono s16le."""
import numpy as np, sys
R = 44100
N = {'C':0,'C#':1,'D':2,'E':4,'F':5,'F#':6,'G':7,'A':9,'Bb':10,'B':11}
def hz(n): return 440 * 2 ** ((N[n[:-1]] + 12 * (int(n[-1]) + 1) - 69) / 12)
TOTAL = 20.0
out = np.zeros(int(R * (TOTAL + 3)))
STOPS = [(0.5, .25), (1, 1), (2, .7), (3, .28), (4, .4), (6, .12), (8, .16)]
def play(t, dur, note, vol=1.0):
    n = int(R * (dur + .06)); x = np.arange(n) / R; f = hz(note)
    y = sum(a * np.sin(2 * np.pi * f * h * x + h) for h, a in STOPS if f * h < 9000)
    env = np.minimum(1, x / .012) * np.clip((dur + .06 - x) / .06, 0, 1)
    i = int(R * t); out[i:i + n] += vol * y * env
def octaves(t, dur, name):
    play(t, dur, name, .8); play(t, dur, name[:-1] + str(int(name[-1]) - 1), .8)
def line(t, notes):
    for name, d in notes:
        if name: octaves(t, d * .97, name)
        t += d
    return t
t = 0.1
t = line(t, [('A5',.11),('G5',.11),('A5',1.35),(None,.3),('G5',.13),('F5',.13),('E5',.13),('D5',.13),('C#5',.42),('D5',.95),(None,.6)])
t = line(t, [('A4',.11),('G4',.11),('A4',1.1),(None,.25),('E4',.3),('F4',.3),('C#4',.3),('D4',.85),(None,.55)])
t = line(t, [('A3',.11),('G3',.11),('A3',1.35),(None,.3),('G3',.13),('F3',.13),('E3',.13),('D3',.13),('C#3',.42),('D3',.95),(None,.45)])
# Pedal D, the diminished chord builds up over it, then D major
end = TOTAL - .4; res = end - 2.9
play(t, end - t, 'D2', 1.0)
step = .38
for i, c in enumerate(['C#3','E3','G3','Bb3','C#4','E4']):
    play(t + .6 + i * step, res - (t + .6 + i * step), c, .6)
for c in ['D3','A3','D4','F#4']: play(res, end - res, c, .7)
print('chord', round(t, 1), 'resolves', round(res, 1), file=sys.stderr)
# A little church: echoes with decay
rng = np.random.default_rng(565); L = int(R * 1.3)
ir = rng.standard_normal(L) * np.exp(-np.arange(L) / R * 4.5); ir /= np.sqrt((ir ** 2).sum())
size = 1 << int(np.ceil(np.log2(len(out) + L)))
wet = np.fft.irfft(np.fft.rfft(out, size) * np.fft.rfft(ir, size), size)[:len(out)]
y = (out + .3 * wet)[:int(R * TOTAL)]
y[-int(R * .4):] *= np.linspace(1, 0, int(R * .4)) ** 2
y = np.tanh(y / np.abs(y).max() * 1.6) * .8
(y * 32767).astype('<i2').tofile(sys.argv[1])
