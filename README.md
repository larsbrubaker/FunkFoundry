# Funk Foundry

[![Funk Foundry playing a recorded loop](readme_hero.png)](https://larsbrubaker.github.io/FunkFoundry/)

A drum machine, synth and live display for the Akai MPD26, written in Rust on
[agg-gui](https://github.com/larsbrubaker/agg-gui). Its kits are synthesized, and any pad can
play a sound of your own instead.

**[Play it in your browser](https://larsbrubaker.github.io/FunkFoundry/)**, with or without an MPD26.
Or [**download it**](https://github.com/larsbrubaker/FunkFoundry/releases/latest) for Windows, macOS or
Linux, where the pads answer sooner. The [Rust Apps Launcher](https://github.com/larsbrubaker/Launcher)
installs it too, and keeps it up to date.

- **Windows:** `funk-foundry-<version>-windows-x86_64-setup.exe` installs it; the `.zip` runs from any folder.
- **macOS** (Apple Silicon and Intel): unzip `Funk.Foundry-<version>-macos-universal.zip` and move the app
  to Applications. It is not signed with an Apple Developer ID, so the first time open **System Settings ▸
  Privacy & Security** and click **Open Anyway**. Installed by the launcher, it needs none of this.
- **Linux:** `funk-foundry-<version>-linux-x86_64.tar.gz`.

Plug the MPD26 in before or after starting; Funk Foundry finds it either way. In a browser, allow MIDI
when it asks; Chrome, Edge and Firefox have it, Safari does not. Songs made there stay in that browser,
and exports arrive among your downloads.

## First run: LEARN MY MPD26

Each MPD26 preset sends different notes and CC numbers, so Funk Foundry learns yours. Press **LEARN MY
MPD26** and follow the display: choose bank A on the unit, hit pads 1 to 16, move the faders, turn
the knobs, press the transport buttons. The map is saved. The other banks are taken to start an
octave apart; if yours do not, choose the bank on screen and on the unit and press LEARN again.

The unit's bank buttons send nothing, so Funk Foundry sees a change of bank from the notes. Pads 13 to 16
send the same notes as pads 1 to 4 of the next bank: after changing bank, hit any of pads 5 to 12 and
Funk Foundry follows.

Knobs and faders cannot be read either until they move. Funk Foundry starts from where they last were and
marks each "move me" until the unit reports it.

The knobs must send control changes, not increments (NRPN), which is one of their edit modes.

## Making a tune

![A clip's notes and the song's sections](readme_arrange.png)

1. **Record clips.** Pick one of the eight slots, press REC and play. The loop starts at your first
   hit, or after a counted bar with the click on, and every time round adds a layer. With AUTO on,
   the first take also sets the length: press REC again where the clip should end.
   Played something good without REC? **KEEP WHAT I PLAYED** makes a clip of it, at the tempo you
   played it at. Over a playing loop it adds the last time round to that loop. Knobs turned while
   recording are part of the clip; right-click a knob to forget its moves.
2. **Edit them** on the ARRANGE page (Tab turns the page). Click the grid to add a note, drag it to
   move it, drag the end of a bass or keys note to stretch it, right-click to remove it. Drag in the
   lane below to change how hard notes are hit. Shift-drag selects; then Delete, the arrows, or
   Cmd+D, which repeats the selection after itself. Cmd+Z undoes everything, recording included.
   Cmd or Ctrl with C, X and V copies whatever you clicked last: notes, a clip or a section.
3. **String them together.** ADD THIS CLIP puts the clip at the end of the song. Drag sections to
   reorder them, set how many bars each lasts, and drop drums, percussion, bass or keys out of any.
   Or **perform the song**: with PADS LAUNCH on, pads 1 to 8 start clips on the next bar and pads 9
   to 12 drop banks out and in. Press REC first and the time you leave each clip playing becomes the
   length of its section.
4. **Take it with you.** EXPORT saves the song as a WAV or a 320 kbps MP3, wherever you choose; it starts in
   the folder you chose last. Exports are brought up to the loudness of other records (-9 LUFS), their
   peaks held by a limiter. REC AUDIO records what you hear while
   you play, knob moves included, without the click.

Songs save themselves in `Music/Funk Foundry/Songs`, recorded audio goes to `Music/Funk Foundry/Recordings`, and
neither ever replaces another file. Double-click a clip, or click the song's name, to rename it.
SONGS also has a demo tune to take apart.

A clip made shorter keeps the notes that no longer fit, and shows them again when it is made longer.

`funk-foundry listen "My song" picture.png` measures a song (loudness, balance, each bank and section)
and writes out its notes, so an assistant that cannot hear can still give feedback. It takes WAV files
too. `funk-foundry export "My song" song.mp3` saves one without opening the window.

**Your own sounds:** drop WAV or MP3 files on a pad, or press PAD SOUND to load one, trim it by its two
flags and set its level. Up to 30 seconds each; the song keeps its own copy in `Music/Funk Foundry/Sounds`.

**Rolls:** with ROLL on, a held pad repeats at the SNAP grid, louder the harder you press.

**Feel:** on the ARRANGE page, drag SWING to delay every other sixteenth, and LOOSE to let notes stray
from the grid and in force, as a drummer's do. Neither changes the notes themselves.

**Snap:** click SNAP to choose the grid that recorded and written notes go to, from quarter notes to
thirty-seconds and triplets, or OFF to keep your own timing. Notes already there stay put.

**Tempo:** click the BPM to tap it, type it or halve and double it, or drag it up and down. T taps from
anywhere, on either page.

## Controls

| On the MPD26 | Does |
| --- | --- |
| Bank A / B / C / D | Drums / percussion / bass / keys (both tonal banks are in A minor pentatonic) |
| Pressure on a held bass or keys pad | Opens the sound and adds vibrato |
| K1 to K6 | Filter (low-pass left, high-pass right), resonance, drive, delay, reverb, tune (bends notes that are sounding, a semitone at a time) |
| F1 to F6 | Drums, percussion, bass, keys, note length, master |
| REC | Records into the clip, or your launches into the song |
| PLAY / STOP | Plays / stops the clip or the song; STOP again goes back to the first section |
| << / >> | Undoes the last pass or edit / switches the click |

The MPD26 does not say which bank is chosen, and its own presets give neighbouring banks four notes in
common, so the bank can only be guessed from them. `mpd26/funk-foundry-preset-01.syx` (or `-30`, for that
slot) gives every bank its own: A 36-51, B 52-67, C 68-83, D 84-99. Play the file to the unit with any
SysEx program while it is in Preset Mode, then use LEARN in each bank. The presets it replaced are there too.

Without the unit: click the pads, or use `Z X C V`, `A S D F`, `Q W E R`, `1 2 3 4`. Space plays and
stops, Enter records, Backspace undoes, B changes bank, T taps the tempo, N
switches ROLL. Right-click a pad to give it a sound.

## Building

`funk-foundry-core` holds everything that can be tested, `funk-foundry-native` the desktop window and
`funk-foundry-web` the browser's page. On Linux, install `libasound2-dev` and `libgtk-3-dev` first.

```bash
cargo run --release
cargo test --workspace
wasm-pack build funk-foundry-web --target web --out-dir ../web/pkg --no-typescript --no-pack
python3 -m http.server 5198 --directory web
```

A `v<version>` tag matching `Cargo.toml` builds the downloads and publishes them
(`.github/workflows/release.yml`). The icon comes from the launcher's `app_icons` example.
