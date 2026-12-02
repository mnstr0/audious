# audios

A local audio player in Rust, built for hi-res playback (up to 24-bit / 192 kHz and beyond) with
bit-perfect output when the device supports the file's native format.

## Layout

```
crates/audios-core   engine library (decode, resample, output, playback thread)
crates/audios-cli    `audios` command-line player
scripts/             test-file generator
```

The engine knows nothing about the UI: a TUI/GUI only needs to send `Command`s to a `Player` and
render the `Event`s it gets back.

## Formats

| Container            | Codecs                                   |
|----------------------|------------------------------------------|
| WAV, AIFF, CAF       | PCM 8/16/24/32-bit int, 32/64-bit float  |
| FLAC                 | FLAC                                     |
| MP4 / M4A            | ALAC, AAC-LC                             |
| Ogg                  | Vorbis, Opus, FLAC                       |
| MKV / WebM           | PCM, FLAC, Vorbis, Opus, AAC             |
| MP3 / MP2 / MP1, ADTS AAC | MPEG audio, AAC                     |

Decoding uses [symphonia](https://github.com/pdeljanov/Symphonia) (pure Rust). Opus decoding uses
the system **libopus**, so it must be installed (`pacman -S opus`, `apt install libopus0
libopus-dev`).

Not supported yet: WavPack, Monkey's Audio (APE), DSD (DSF/DFF), multichannel Opus.

## Usage

```sh
cargo run --release -p audios-cli -- devices              # outputs + supported formats
cargo run --release -p audios-cli -- info song.flac       # stream details and tags
cargo run --release -p audios-cli -- play *.flac          # play in order
cargo run --release -p audios-cli -- play -d "hw:CARD=USB" album/*.flac
```

While playing, type a command and press enter: *(empty)*/`p` pause or resume, `n` next, `b` back,
`s 90` / `s +10` / `s -10` seek, `v 0.5` volume, `q` quit.

## Signal path and bit-perfect playback

```
file ─▶ symphonia ─▶ f32 interleaved ─▶ [channel map] ─▶ [resampler] ─▶ ring buffer ─▶ device callback
```

* Samples are carried as `f32`, whose 24-bit mantissa represents 16/24-bit PCM exactly. A unit
  test checks the int → f32 → i32/i24 round trip.
* The output is opened **at the file's own sample rate** when the device supports it, preferring
  `i32` > `i24` > `f32` > `i16`. The CLI prints `bit-perfect` when nothing is altered.
* If the device can't run at that rate, the engine resamples (rubato FFT resampler) to the
  device's default rate and says so.
* Volume is skipped when it is 1.0. Any other value means samples are scaled, so the output is no
  longer bit-perfect.
* Consecutive tracks with the same rate and channel count play **gaplessly** on the same stream.
  A format change reopens the device at the new rate.

### Linux: PipeWire / PulseAudio

The `default` and `pipewire` devices go through the sound server, which resamples everything to
its own graph rate (often 48 kHz) unless told otherwise. Two options:

1. **Let PipeWire follow the file's rate.** Create
   `~/.config/pipewire/pipewire.conf.d/10-rates.conf`:
   ```
   context.properties = {
       default.clock.allowed-rates = [ 44100 48000 88200 96000 176400 192000 ]
   }
   ```
   then `systemctl --user restart pipewire`. Check with `pw-top` while playing.
2. **Bypass the server.** Use exclusive mode (below), or play straight to the DAC with `-d "hw:CARD=<name>"` (see `audios
   devices`). This needs exclusive access, so the device must not be in use by PipeWire. In
   `pavucontrol`, set the card profile to *Off*.

### Exclusive mode (`-x`)

```sh
audios play -x USB album/*.flac        # card index, ALSA id, or part of its name ("bifrost")
```

This plays straight to the card's raw `hw:` device, the same way Audacious's ALSA output does:
no sound server, no mixing, no resampling. The DAC switches its clock for every rate change
(you'll hear the relay click on DACs that have one). To get the card away from PipeWire, the
player:

1. Suspends the card's sink. That's enough if nothing else is using the DAC.
2. If apps keep streams open on it (editors, browsers and games often do, even when silent),
   switches the card's PipeWire profile to **Off** for the session. Those apps' audio moves to
   your next output in the meantime.
3. On exit (`q`, end of queue or Ctrl+C), restores the profile and your default output.

If the player is killed hard (e.g. `kill -9`) it can't restore anything. Turn the card back on in
pavucontrol → Configuration, or run
`pactl set-card-profile <card> output:analog-stereo` (`pactl list short cards` shows names).

`audios devices` marks raw devices that are currently held as `(busy: held by …)`.

To see what the hardware is actually running at:
`cat /proc/asound/card*/pcm*p/sub0/hw_params`.

## Development

```sh
./scripts/gen-test-audio.sh        # writes ./test-audio (needs ffmpeg with libmp3lame/libvorbis/libopus)
cargo test --workspace             # decode tests skip themselves if test-audio/ is missing
cargo clippy --workspace --all-targets -- -D warnings
```
