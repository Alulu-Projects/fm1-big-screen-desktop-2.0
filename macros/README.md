# Macros: the file format

Each firmware family has one text file here, built into the app (`src/macros.rs`, `FILES`). The app shows the list
whose `match` words appear in the name the firmware reports (SLOOP 2.8.5 > `sloop.txt`).

Lines starting with `#` are notes. Columns are separated by **tabs**.

```
family	SLOOP
match	SLOOP
group	Tempo and click
macro	Tempo 100	safe	The tempo to exactly 100 BPM (GLO > GLOBAL > BPM, global 0).
  set global 0 100
macro	Mute track 1	safe	Mutes track 1, or unmutes it: GLO + key 1 [447].
  hold GLO
  key 1
  release GLO
```

- `group NAME`: a heading; the macros after it show under it.
- `macro NAME safe|confirm ABOUT`: a macro. `confirm` asks **Yes, do it** first; anything that records, saves,
  clears or erases must be `confirm` (a test checks every macro that touches SAVE or REC). ABOUT shows on hover;
  give the manual's line numbers in brackets.
- Then its steps, indented:

| Step | What it does |
| --- | --- |
| `tap BUTTON` | press and let go (OCT- OCT+ FX SEL ENV LFO EDIT GLO HOME SAVE ARP SEQ PLAY REC) |
| `hold BUTTON` / `release BUTTON` | hold it down / let it go (anything still held is let go at the end) |
| `key N` / `key F#3` | a key: white key 1–16, or by name F3 … G5 (`hold key` / `release key` too) |
| `turn KNOB N` | N clicks (minus: anticlockwise) on SELECT, ALGORITHM, KNOB 1–4, PRESETS, MASTER |
| `wait MS` | a pause |
| `set global ID VALUE` / `set track ID VALUE` | Felucca family: a setting straight to its value (editor SET; `track` = the selected track) |
| `store sound N` | Felucca family: the selected track's sound into user slot N (1–32) |

Presses go out through the Big Screen remote (`F0 7D 'F' 'S' 07 id down F7`, knobs `04`), so a family needs firmware
with Big Screen remote control. `set` and `store` need SLOOP's editor protocol (`web/EDITOR_PROTOCOL.md` in its
source); the ids and choices are read from the FM-1 with the editor's DESC command.

Prefer `set` over counting knob clicks: menu choices wrap round (OFF > REC > ON > OFF), so "turn to the end, then
count" lands on the wrong one. Number settings (BPM) stop at their ends, so clicks are fine there.
