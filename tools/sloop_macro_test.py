# Runs SLOOP macros from macros/sloop.txt on the FM-1 (same bytes and timing as src/macros.rs) and checks the result
# through SLOOP's editor protocol; puts every setting back at the end.
import mido, time, sys, re
SRC = sys.argv[1]
BUTTONS = ["OCT-","OCT+","FX","SEL","ENV","LFO","EDIT","GLO","HOME","SAVE","ARP","SEQ","PLAY","REC"]
KNOBS = ["SELECT","ALGORITHM","KNOB 1","KNOB 2","KNOB 3","KNOB 4","PRESETS","MASTER"]
WHITE = [0,2,4,6,7,9,11,12,14,16,18,19,21,23,24,26]
def key(s):
    if s.isdigit(): return 14 + WHITE[int(s)-1]
    m = re.match(r"([A-G]#?)(\d)", s.upper()); pcs=["C","C#","D","D#","E","F","F#","G","G#","A","A#","B"]
    return 14 + int(m[2])*12 + pcs.index(m[1]) - 41
macros = {}; cur = None
for line in open(SRC):
    if not line.strip() or line.lstrip().startswith('#'): continue
    c = line.rstrip('\n').split('\t')
    if c[0] == 'macro': cur = macros.setdefault(c[1], [])
    elif line.startswith('  ') and cur is not None: cur.append(line.split())
port_i = mido.open_input('Felucca'); port_o = mido.open_output('Felucca')
def sx(b): port_o.send(mido.Message('sysex', data=b))
def press(i, d): sx([0x7D,70,83,7,i,int(d)])
def turn(k, n): sx([0x7D,70,83,4,k,n & 127])
def ed(cmd, *a, want=None):
    for _ in port_i.iter_pending(): pass
    sx([0x7D,70,76,cmd,*a]); t=time.time()
    while time.time()-t < 1.5:
        for m in port_i.iter_pending():
            if m.type=='sysex' and list(m.data[:4])==[0x7D,70,76,cmd]: return list(m.data[4:])
        time.sleep(0.005)
    raise RuntimeError(f'no reply to editor cmd {cmd}')
def v14(lo,hi): return (lo|hi<<7)-8192
def get(scope, i): r=ed(2,scope,i); return v14(r[2],r[3])
def set_(scope, i, v): w=v+8192; ed(3,scope,i,w&127,w>>7)
def mute(t): r=ed(28,t); return r[3]
def run(name):
    held=[]
    for w in macros[name]:
        if w[0]=='tap': i=BUTTONS.index(w[1]); press(i,1); time.sleep(.12); press(i,0); time.sleep(.16)
        elif w[0]=='key': i=key(w[1]); press(i,1); time.sleep(.12); press(i,0); time.sleep(.16)
        elif w[0]=='hold': i=key(w[2]) if w[1]=='key' else BUTTONS.index(w[1]); press(i,1); held.append(i); time.sleep(.16)
        elif w[0]=='release': i=key(w[2]) if w[1]=='key' else BUTTONS.index(w[1]); press(i,0); held.remove(i); time.sleep(.16)
        elif w[0]=='turn': turn(KNOBS.index(' '.join(w[1:-1]).replace('_',' ')), int(w[-1])); time.sleep(.16)
        elif w[0]=='wait': time.sleep(int(w[1])/1000)
        elif w[0]=='set': set_(1 if w[1]=='global' else 0, int(w[2]), int(w[3])); time.sleep(.16)
        else: raise RuntimeError(f'not tested here: {w}')
    for i in held: press(i,0)
    time.sleep(0.4)
sel = ed(27)[0]
G = {i:get(1,i) for i in (0,1,2,24,33,34,35)}
P = {i:get(0,i) for i in (0,17,23,25,26,29,49)}
M = {t:mute(t) for t in range(4)}
print('before: track', sel+1, 'globals', G, 'track', P, 'mutes', M)
ok=bad=0
def check(name, what, want):
    global ok, bad
    run(name); got = what()
    if got == want: ok+=1; print(f'  OK   {name}: {got}')
    else: bad+=1; print(f'  FAIL {name}: got {got}, wanted {want}')
try:
    for b in (80,90,100,110,120): check(f'Tempo {b}', lambda: get(1,0), b)
    check('Tempo up 5', lambda: get(1,0), 125); check('Tempo down 5', lambda: get(1,0), 120)
    for n,v in (('Swing 25',25),('Swing 50',50),('Swing off',0)): check(n, lambda: get(1,1), v)
    for n,v in (('Click on',2),('Click only when recording',1),('Click off',0)): check(n, lambda: get(1,2), v)
    for n,v in (('Arp up',1),('Arp down',2),('Arp up and down',3),('Arp random',4),('Arp off',0)): check(n, lambda: get(0,17), v)
    check('Arp hold on', lambda: get(0,23), 1); check('Arp hold off', lambda: get(0,23), 0)
    for n,v in (('Scale major',1),('Scale minor',2),('Scale pentatonic',5),('Scale blues',12),('Scale chromatic (all notes)',0)): check(n, lambda: get(0,26), v)
    for n,v in (('Chords triads',1),('Chords 7ths',2),('Chords power',5),('Chords off',0)): check(n, lambda: get(0,49), v)
    for n in (8,16,32,64): check(f'Pattern length {n} steps', lambda: get(0,29), n)
    for n,v in (('Track level full',127),('Track level half',64),('Track level 100',100)): check(n, lambda: get(0,0), v)
    check('Tracks on MIDI ch 1-4', lambda: [get(1,33),get(1,34),get(1,35),get(1,24)], [1,2,3,4])
    check('Drums on MIDI ch 10', lambda: get(1,24), 10)
    for t in range(4):
        check(f'Mute track {t+1}', lambda: mute(t), 1-M[t]); check(f'Mute track {t+1}', lambda: mute(t), M[t])
    for k,v in (('C',0),('D',2),('E',4),('F',5),('G',7),('A',9)): check(f'Key of {k}', lambda: get(0,25), v)
finally:
    for i,v in G.items(): set_(1,i,v)
    for i,v in P.items(): set_(0,i,v)
    for t in range(4):
        if mute(t)!=M[t]: run(f'Mute track {t+1}')
    print('after (put back):', {i:get(1,i) for i in G}, {i:get(0,i) for i in P}, {t:mute(t) for t in range(4)})
    print(f'{ok} OK, {bad} failed')
