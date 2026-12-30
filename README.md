# Beatwell

![Beatwell playing a recorded loop](readme_hero.png)

A drum machine, synth and live display for the Akai MPD26, written in Rust on
[agg-gui](https://github.com/larsbrubaker/agg-gui). Every sound is synthesized; there are no samples.

```bash
cargo run --release
```

Plug the MPD26 in before or after starting; Beatwell finds it either way.

## First run: LEARN MY MPD26

Each MPD26 preset sends different notes and CC numbers, so Beatwell learns yours. Press **LEARN MY
MPD26** and follow the display: hit pads 1 to 16, move the faders, turn the knobs, press the
transport buttons. The map is saved. Until then the pads are taken to run up from note 36, and any
other note still plays something. To map pads of another bank, choose that bank first.

The knobs must send control changes, not increments (NRPN), which is one of their edit modes.

## Controls

| On the MPD26 | Does |
| --- | --- |
| Bank A / B / C / D | Drums / percussion / bass / keys (both tonal banks are in A minor pentatonic) |
| Pressure on a held bass or keys pad | Opens the sound and adds vibrato |
| K1 to K6 | Filter (low-pass left, high-pass right), resonance, drive, delay, reverb, tune |
| F1 to F6 | Drums, percussion, bass, keys, note length, master |
| REC | Records a two-bar loop, starting at your first hit; every pass adds a layer |
| PLAY / STOP | Plays / stops the loop |
| << / >> | Undoes the last layer / switches the click |

Without the unit: click the pads, or use `Z X C V`, `A S D F`, `Q W E R`, `1 2 3 4`. Space plays and
stops, Enter records, Backspace undoes, B changes bank.
