# Third-party notices

Audious itself is licensed under the Apache Licence 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE)),
with its own copyright notice in [`NOTICE`](NOTICE). It also contains, or is
built with, work from the projects below, each under its own licence. This file lists the parts
taken from Audacious and Zed, the bundled themes and icons, the data behind the Earth
visualizers (Natural Earth, NOAA's ETOPO 2022, NASA's Blue Marble and Black Marble, NASA's CGI Moon Kit,
ESA's Hipparcos Catalogue and JPL's planet positions), the crates patched in `vendor/`,
libopus (built into the macOS and Windows programs), and the MPL-2.0 crates (whose licence asks binaries to say where their source is). Every Rust crate
built into Audious, with its licence text, is listed in
[`THIRD-PARTY-CRATES.md`](THIRD-PARTY-CRATES.md), made by `scripts/update-crate-licences.sh`
(run it after changing dependencies). Include both files when handing out a build.

The app shows the same credits and the full licence texts under About → About Audious… →
Show licence texts. The copies it shows are in `crates/audious-gui/assets/licences/` (plus the
theme and icon licences next to those files).

## Background Music effect (from audacious-plugins)

`crates/audious-core/src/background_music.rs` is a port of the "Background Music" effect from
[audacious-plugins](https://github.com/audacious-media-player/audacious-plugins)
(`src/background_music/`). A copy of its licence is in
`crates/audious-gui/assets/licences/LICENSE-background-music`.

```
Copyright 2023 Michel Fleur

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice,
   this list of conditions, and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions, and the following disclaimer in the documentation
   provided with the distribution.

This software is provided "as is" and without any warranty, express or
implied. In no event shall the authors be liable for any damages arising from
the use of this software.
```

## One Dark and One Light themes (from Zed)

The built-in One Dark (the default theme, and what the Dynamic themes look like before a cover loads) and One Light in
`crates/audious-gui/assets/themes/one.json` are converted from
[Zed](https://github.com/zed-industries/zed)'s `assets/themes/one/one.json`, keeping only the
colors Audious uses. A copy of the licence is in
`crates/audious-gui/assets/themes/LICENSE-one`.

```
The MIT License (MIT)

Copyright (c) 2014 GitHub Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Built-in themes (from Zed theme extensions)

The theme files below, in `crates/audious-gui/assets/themes/`, are converted from the Zed
theme extensions listed into Audious's own theme format, keeping only the colors Audious uses
(see the README in that folder). They are built into the program. Each is under the MIT
licence; the copies are in `LICENSE-*` next to each file. The licence text is the
same for all four, after its copyright line. The app shows these credits, and the full licence
texts, in About → About Audious… → Built-in themes → Show licence texts.

- Catppuccin (`catppuccin.json`), from [catppuccin/zed](https://github.com/catppuccin/zed): Copyright (c) 2021 Catppuccin
- Dracula (`dracula.json`), from [dracula/zed](https://github.com/dracula/zed): Copyright (c) 2023 Dracula Theme
- Nightfox (`nightfox.json`), from [cange/nightfox.zed](https://github.com/cange/nightfox.zed): Copyright (c) 2024 Christian Angermann
- Tokyo Night (`tokyo-night.json`), from [ssaunderss/zed-tokyo-night](https://github.com/ssaunderss/zed-tokyo-night): Copyright (c) 2024 Austin Saunders

```
MIT License

Copyright (c) <year> <copyright holder, as listed above>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## GPUI (from Zed)

Audious is built with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), used
as the `gpui` crate (and its `gpui_*` helper crates), version 0.3.0. Two of the helpers,
`gpui_renderer_wgpu` and `gpui_platform_apple`, are copies in `vendor/` with one small change
each: gradients are drawn without a dot pattern (see `vendor/README.md`).

Two of Audious's files are adapted from examples that ship with GPUI, and say so at the top:

- `crates/audious-gui/src/ui/text_input.rs`, from `examples/input.rs`;
- `crates/audious-gui/src/ui/window_frame.rs`, from `examples/window_shadow.rs`.

GPUI's licence, with its copyright line, is in `crates/audious-gui/assets/licences/LICENSE-gpui`.

```
Copyright 2022 - 2025 Zed Industries, Inc.

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

	http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```

The full Apache Licence 2.0 text is in [`LICENSE-APACHE`](LICENSE-APACHE).

## libopus (built into the macOS and Windows programs)

[libopus](https://opus-codec.org), the reference Opus decoder, decodes `.opus` files. On macOS and Windows,
Audious builds version 1.6.1 from the source the [opusic-sys](https://github.com/DoumanAsh/opusic-sys)
crate carries and puts it inside the program (its `bundled` feature, see
`crates/audious-core/Cargo.toml`). On Linux, Audious uses the system's own libopus (the `opus`
package) and doesn't include it. It is under the BSD-3-Clause licence; the full text is in
`crates/audious-gui/assets/licences/LICENSE-opus`.

```
Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
                    Jean-Marc Valin, Timothy B. Terriberry,
                    CSIRO, Gregory Maxwell, Mark Borgerding,
                    Erik de Castro Lopo, Mozilla, Amazon
```

## Symphonia and other MPL-2.0 crates

These crates are under the [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/). Its full
text is in `crates/audious-gui/assets/licences/LICENSE-MPL-2.0` (and in each `vendor/symphonia-*`
folder). Their source is available at the links below.

- [Symphonia](https://github.com/pdeljanov/Symphonia), audio decoding: Copyright (c) 2019-2026
  The Project Symphonia Developers. Audious changes three of its
  crates, `symphonia-format-isomp4`, `symphonia-codec-aac` and `symphonia-bundle-flac` (the last
  with a fix by nolight132 from [Sonora's copy](https://github.com/sonorahq/Symphonia)). The
  changed source is in the `vendor/symphonia-*` folders (each edit marked with an `audios patch`
  or `audious patch` comment; see `vendor/README.md`), and stays under the MPL-2.0.
- [mpris-server](https://github.com/SeaDve/mpris-server), KDE media controls: by Dave Patrick
  Caberto. Used unmodified.
- [nucleo-matcher](https://github.com/helix-editor/nucleo), library search: by Pascal Kuthe.
  Used unmodified.
- [option-ext](https://github.com/soc/option-ext), pulled in by GPUI's font code: by Simon
  Ochsenreither. Used unmodified.
- [dwrote](https://github.com/servo/dwrote-rs), pulled in by GPUI's font code on Windows: by The
  Servo Project Developers. Used unmodified.

## Lucide icons

Most icons in `crates/audious-gui/assets/icons/` are from [Lucide](https://lucide.dev). The full
licence, including which icons come from the Feather project, is in
[`crates/audious-gui/assets/icons/LICENSE-LUCIDE`](crates/audious-gui/assets/icons/LICENSE-LUCIDE).

```
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

```

Icons derived from Feather (listed in `LICENSE-LUCIDE`) are also under:

```
Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Ideas borrowed, no code copied

These features follow how Audacious and other projects behave or look, but their code is
written from scratch, so no licence terms apply. They are listed for credit:

- ReplayGain rules (`replay_gain.rs`), after Audacious's `output.cc`.
- Silence removal threshold (`silence.rs`), after the Silence Removal plugin in
  audacious-plugins (`src/silence-removal`, Copyright 2014 John Lindgren, BSD-style licence).
  None of the plugin's code is used.
- Extra Stereo (`extra_stereo.rs`), after the Extra Stereo plugin in audacious-plugins
  (`src/stereo_plugin`, written by Johan Levin, 1999, and modified by John Lindgren,
  2009-2012). None of the plugin's code is used.
- Where lyrics are looked for (`audious-library/src/lyrics.rs`): the file's tags, then a
  `.lrc` file next to it, after the lyrics plugin in audacious-plugins (`src/lyrics-common`,
  Copyright 2010-2019 Ariadne Conill, 2024-2025 Thomas Lange, under an ISC-style licence).
  The LRC reader, the lyrics view and the blurred backdrop are Audious's own; none of the
  plugin's code is used.
- Playlist import and export (`audious-library/src/import.rs`, `export.rs`): the formats read
  and written, and how each is read, follow Audacious's playlist plugins in audacious-plugins
  (export writes the formats Audacious can save):
  - `src/m3u`: Copyright 2006-2010 William Pitcock, Tony Vroon, George Averill, Giacomo
    Lozito, Derek Pomery and Yoshiki Yazawa, and John Lindgren (GPL, version 2 or later).
  - `src/pls`: Copyright 2006 William Pitcock, Tony Vroon, George Averill, Giacomo Lozito,
    Derek Pomery and Yoshiki Yazawa; 2011-2013 John Lindgren (GPL, version 2 or later).
  - `src/xspf`: Copyright 2006 William Pitcock, Tony Vroon, George Averill, Giacomo Lozito,
    Derek Pomery, Yoshiki Yazawa and Matti Hämäläinen; 2011 John Lindgren (GPL, version 2 or
    later).
  - `src/asx` (the older, INI-style ASX): Copyright 2010-2013 William Pitcock and John Lindgren
    (BSD-style licence).
  - `src/asx3` (XML ASX): Copyright 2013 Martin Steiger and John Lindgren (BSD-style licence).
  - `src/audpl` (Audacious's own `.audpl` format): Copyright 2011-2016 John Lindgren
    (BSD-style licence).

  None of the plugins' code is used. The format detection from a file's contents, the
  encoding fallbacks, the Windows-path handling, the WPL reader and finding moved tracks in the
  library are Audious's own.
- Importing from Audacious (`import.rs`, `paths.rs`, `workspace.rs`): leaving out the
  "Library" playlist and bringing over its music folder instead, from `path=` in the
  `[search-tool]` section of Audacious's `config`, follow the Search Tool plugin in
  audacious-plugins (`src/search-tool-qt`, Copyright 2011-2019 John Lindgren, Ariadne Conill
  and René J.V. Bertin, BSD-style licence), which keeps that playlist as a copy of the folder.
  Audious only reads Audacious's files and never changes them; none of the plugin's code is
  used.
- WavPack, Monkey's Audio, True Audio, Shorten, AU and ADX files (`audious-core/src/formats/`):
  which formats to add follows the input plugins of audacious-plugins:
  - `src/wavpack` (WavPack), by the Audacious developers.
  - `src/ffaudio` (Monkey's Audio, True Audio, Shorten and ADX, through FFmpeg): Copyright 2009
    William Pitcock and Matti Hämäläinen; 2011-2016 John Lindgren (BSD-style licence).
  - `src/sndfile` (AU, through libsndfile): Copyright 2005-2011 Audacious development team;
    based on the xmms_sndfile plugin, Copyright 2000, 2002 Erik de Castro Lopo (GPL, version 2 or
    later).

  Those plugins hand the decoding to libraries; Audious has decoders of its own instead. None of
  the code of the plugins or of the libraries (libwavpack, FFmpeg, libsndfile) is used or
  included. The calculations and constant tables are part of each format, so any decoder has the
  same ones. The formats were made by David Bryant (WavPack), Matthew Ashland (Monkey's Audio),
  Alexander Djourik and Pavel Zhilin (True Audio), Tony Robinson (Shorten), Sun Microsystems and
  NeXT (AU) and CRI Middleware (ADX). The decoders are checked against FFmpeg and its public test
  files, which `scripts/get-reference-audio.sh` downloads and which are not part of Audious.
- Blur Scope, Theme Blur Scope and Dynamic Blur Scope visualizers (`blur_scope.rs`, chosen in
  `visualizer.rs`), after the Blur Scope plugin in audacious-plugins (`src/blur_scope`,
  Copyright 2010-2012 John Lindgren; based on BMP, Copyright 2003-2004 the BMP development
  team, and on XMMS, Copyright 1998-2003 the XMMS development team; GPL, version 2 or later).
  The look (a new waveform every 30 ms over a picture that is blurred and darkened each time,
  so old waveforms spread out like smoke) is recreated on the GPU from a model of what the
  plugin's blur does; none of its code is used.
- Track notifications (`audious-gui/src/notifications.rs`): a low-urgency popup when
  a new track starts, with the title, artist and album, the cover, and Pause and Next buttons,
  after the Desktop Notifications plugin in audacious-plugins (`src/notify`, Copyright 2010
  Maximilian Bogner; 2011-2013 John Lindgren and Jean-Alexandre Anglès d'Auriac; GPL, version 3
  or later). Audious talks to the freedesktop notification server over D-Bus itself (on macOS,
  to Apple's notification centre) rather than through libnotify; none of the plugin's code is
  used.
- Spectrum visualizer (`spectrum.rs`): its smoothing, gravity fall, autosens, bar count and
  Monstercat smoothing follow [CAVA](https://github.com/karlstav/cava) by Karl Stavestrand.
  CAVA is under the MIT licence; none of its code is used.
- Recovering when the sound card is unplugged (`engine.rs`), choosing any output of a sound card
  (`exclusive.rs`), showing when PipeWire resamples (`engine.rs`, `signal.rs`), a sharper filter
  for sample rate conversion (`resample.rs`), gliding volume changes (`output.rs`) and equalizer
  changes (`equalizer.rs`; extended to mono, extra stereo and ReplayGain in `glide.rs`), an
  automatic equalizer preamp (`equalizer.rs`), a limiter that sees loud peaks coming
  (`limiter.rs`), playing MP3s whose header says they are empty (`mpeg_header.rs`; done in a
  different way here), a lower frame rate for the visualizers while the window is in the
  background (`visualizer.rs`), and the build settings for smaller downloads (`release.yml`):
  these came out of studying
  [Sonora](https://github.com/sonorahq/sonora), a music player by the Sonora contributors (GPL,
  version 3). None of Sonora's own code is used. The 32-bit FLAC fix, from its copy of
  Symphonia, is code and is listed under "Symphonia and other MPL-2.0 crates" above.
- Lines, Ribbons, Canyon and Earth visualizers (`lines.rs`, `silk.rs`, `canyon.rs`,
  `canyon_scenes.rs`, `earth.rs` and the files it uses, such as `earth_light.rs` and
  `earth_shots.rs`), with their Theme and Dynamic versions, and Classic Canyon
  (`classic_canyon.rs`): inspired by the music visualizers and the menu's background wave in the PlayStation 3 system
  software by Sony. Canyon has 57 scenes because the PlayStation 3's has 57 presets; only that
  number is the same, and every scene is made up. None of Sony's code, shaders, settings
  values or images are used; every scene, number and color is Audious's own. PlayStation is a
  trademark of Sony Interactive Entertainment; Audious is not affiliated with or endorsed by
  Sony.
- Zed's multi-pane layout and command palette. Audious doesn't read anything from a Zed
  installation, and its themes use Audious's own format.

## Natural Earth map data (public domain)

The Earth visualizers' map data (`earth_land.rs`) is generated by `scripts/gen-earth-land.py`
from [Natural Earth](https://www.naturalearthdata.com), fetched from the
[natural-earth-vector](https://github.com/nvkelso/natural-earth-vector) copy on GitHub:

- Continents and islands: `ne_110m_land`.
- Ice sheets and glaciers: `ne_110m_glaciated_areas`.
- Shallow seas over the continental shelves: `ne_10m_bathymetry_K_200` (where the sea is
  less than 200 metres deep).

Natural Earth is in the public domain: it can be used for any purpose, with no credit
required, and no licence terms apply. It is credited here because it is made by volunteers
and supported by the North American Cartographic Information Society (NACIS). The outlines
are thinned out and stored as whole hundredths of a degree.

## ETOPO 2022 relief data (NOAA)

The Earth visualizers' heights and depths (`HILLS`, `HIGHLANDS`, `HIGH_MOUNTAINS`,
`DEEP_SEA`, `DEEPER_SEA`, `ABYSS` and `DEEPEST_SEA` in `earth_land.rs`) are traced by `scripts/gen-earth-land.py`
from NOAA's ETOPO 2022 global relief model, fetching a point every twelfth of a degree from
NOAA's [CoastWatch ERDDAP server](https://coastwatch.pfeg.noaa.gov/erddap/griddap/ETOPO_2022_v1_15s.html):

> NOAA National Centers for Environmental Information. 2022: ETOPO 2022 15 Arc-Second Global
> Relief Model. NOAA National Centers for Environmental Information.
> <https://doi.org/10.25921/fd45-gt74>

NOAA's terms for the data:

> The data may be used and redistributed for free but is not intended for legal use, since it
> may contain inaccuracies. Neither the data Contributor, ERD, NOAA, nor the United States
> Government, nor any of their employees or contractors, makes any warranty, express or
> implied, including warranties of merchantability and fitness for a particular purpose, or
> assumes any legal liability for the accuracy, completeness, or usefulness, of this
> information.

The snow on the mountains (`earth_snow.rs`) and the heights of the ice sheets
(`crates/audious-gui/assets/earth/ice-heights.png`) come from the same data through
`scripts/gen-earth-ice.py`. The snow is traced into
outlines where the land rises near and above a snowline of our own; the picture holds the average
height of each quarter-degree square on and round the ice sheets.

Audious is not affiliated with or endorsed by NOAA. Of the rest of the data only traced outlines
are included (land above 500, 1,500 and 3,000 metres; sea deeper than 3,000, 4,000, 4,800
and 5,500 metres).

## Blue Marble dry land (NASA)

The Earth visualizers' deserts and dry grasslands (`DRY_GRASSLAND`, `NEAR_DESERT`, `SAND`
and `DUNES` in `earth_land.rs`) are traced by `scripts/gen-earth-land.py` from the colors of NASA's Blue
Marble: Next Generation, the August 2004 base map (`world.200408.3x5400x2700.jpg`), from NASA
Earth Observatory's
[Blue Marble](https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/)
pages:

> NASA Earth Observatory images by Reto Stöckli, NASA's Goddard Space Flight Center.

It may be used on the same terms as Black Marble below. Audious is not affiliated with or
endorsed by NASA. Only the traced outlines are included, not the picture itself.

## Black Marble night lights (NASA)

The Earth visualizers' lights at night (`NIGHT_LIGHTS` in `earth_lights.rs`) are generated by
`scripts/gen-earth-lights.py` from NASA's Black Marble 2016, the greyscale world map one pixel
every 0.1 degrees (`BlackMarble_2016_01deg_gray_geo.tif`), from NASA Earth Observatory's
[Earth at Night](https://earthobservatory.nasa.gov/features/NightLights) page:

> NASA Earth Observatory images by Joshua Stevens, using Suomi NPP VIIRS data from Miguel
> Román, NASA's Goddard Space Flight Center.

NASA's [media usage guidelines](https://www.nasa.gov/nasa-brand-center/images-and-media/)
say its images are generally not subject to copyright in the United States and may be used,
including commercially, as long as they don't imply that NASA endorses a product or service
(images with third-party copyright are marked as such). NASA Earth
Observatory asks that it be credited for its images, as above. Audious is not affiliated
with or endorsed by NASA. Only the map averaged into squares 0.3 degrees across, keeping the
lit ones, is included, not the image itself.

## CGI Moon Kit (NASA's Scientific Visualization Studio)

The face of the Moon in the Earth visualizers (`MOON_FACE` in `earth_moon.rs`) is generated by
`scripts/gen-earth-moon.py` from the color map of NASA's
[CGI Moon Kit](https://svs.gsfc.nasa.gov/4720) (`lroc_color_poles_1k.jpg`, 1024 by 512
pixels):

> NASA's Scientific Visualization Studio. Visualizer: Ernie Wright (USRA). Scientist: Noah
> Petro (NASA/GSFC). Color map adapted from the Lunar Reconnaissance Orbiter Camera's
> Hapke Normalized WAC Mosaic (LROC team, Arizona State University).

NASA's [media usage guidelines](https://www.nasa.gov/nasa-brand-center/images-and-media/)
say its images are generally not subject to copyright in the United States and may be used,
including commercially, as long as they don't imply that NASA endorses a product or service.
NASA's Scientific Visualization Studio asks that it be credited for its work, as above.
Audious is not affiliated with or endorsed by NASA. Only the Moon's near side and
the rim of the far side that shows as the Moon wobbles, turned to greys and averaged into a
flattened map of 84 by 84 cells, are included, not the image itself.

## Hipparcos star data (ESA)

The Earth visualizers' stars (`BRIGHT_STARS` in `earth_stars.rs`) are taken by
`scripts/gen-earth-stars.py` from ESA's Hipparcos Catalogue, using the copy kept by NASA's
[HEASARC archive](https://heasarc.gsfc.nasa.gov/W3Browse/star-catalog/hipparcos.html):

> ESA, 1997: The Hipparcos and Tycho Catalogues, ESA SP-1200.

Credit: ESA. The catalogue is distributed under the
[Creative Commons Attribution-NonCommercial 3.0 IGO licence](https://creativecommons.org/licenses/by-nc/3.0/igo/)
(CC BY-NC 3.0 IGO), as stated on ESA's
[Hipparcos catalogues page](https://www.cosmos.esa.int/web/hipparcos/catalogues).

**This licence does not allow commercial use**, unlike the Apache Licence 2.0 that covers the
rest of Audious. `earth_stars.rs` (and `scripts/gen-earth-stars.py`'s output in general)
may be used and shared freely, but not for commercial purposes. Anyone who wants to
distribute Audious commercially has to remove or replace that file (for example with
randomly placed stars).

Changes made to the data: only stars of magnitude 6 or brighter are kept (about 5,000 of
them, the stars the eye can see on a dark night); stars closer together than 0.05 degrees are merged into one, with their light added
together (colour indexes averaged by their light); and places, magnitudes and colour indexes are
rounded to whole hundredths. Audious is not
affiliated with or endorsed by ESA.

## Planet positions and brightness (NASA/JPL; Mallama and Hilton)

`earth_planets.rs` works out where Mercury, Venus, Mars, Jupiter and Saturn are in the Earth
visualizers' sky, and how bright they look, with formulas and figures from:

> E. M. Standish and J. G. Williams, 1992: *Approximate Positions of the Planets*, published
> by the Solar System Dynamics group, Jet Propulsion Laboratory, California Institute of
> Technology: <https://ssd.jpl.nasa.gov/planets/approx_pos.html> (Table 1, for 1800 to 2050).

> A. Mallama and J. L. Hilton, 2018: *Computing apparent planetary magnitudes for The
> Astronomical Almanac*, Astronomy and Computing 25, 10-24:
> <https://doi.org/10.1016/j.ascom.2018.08.002>.

The tests compare the results with positions and magnitudes from JPL's
[Horizons system](https://ssd.jpl.nasa.gov/horizons/).

Neither source states a licence for its formulas and figures. Only those are used: the code is
our own, and no text, code or images were copied. They are credited here as a courtesy and so
that they can be checked. Changes made: the finer effects in the brightness formulas (such as
Mars's turning) are left out. Audious is not affiliated with or endorsed by NASA, JPL, Caltech
or the authors.
