"""log.py PORT: restarts the board and shows its messages until the sentence is over (needs pyserial)."""
import sys, time, serial
s = serial.Serial(); s.port = sys.argv[1]; s.baudrate = 115200; s.timeout = .2; s.rts = s.dtr = False; s.open()
s.rts = True; time.sleep(.1); s.rts = False
text = ""
start = time.time()
while "sentence: end" not in text and time.time() - start < 300:
    new = s.read(2000).decode("ascii", "replace"); text += new
    print(new, end="", flush=True)
