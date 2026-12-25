<div align="center">

<img src="docs/assets/banner_1280×640px_2.png" alt="nouwall">

# nouwall

**Hardware-aware live wallpapers for Windows, written in Rust.**

Shaders, videos, pictures and web pages behind your desktop icons, with warnings
when a wallpaper is more than your machine can handle.

[![CI](https://github.com/BBguss/Nouwall/actions/workflows/ci.yml/badge.svg)](https://github.com/BBguss/Nouwall/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/BBguss/Nouwall?include_prereleases&sort=semver)](https://github.com/BBguss/Nouwall/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Platform: Windows 10 | 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)](#requirements)
[![Rust](https://img.shields.io/badge/rust-stable-orange?logo=rust)](https://www.rust-lang.org)

English · [Bahasa Indonesia](README.id.md)

</div>

<p align="center">
  <img src="docs/assets/screenshots/library.png" alt="Library with live preview" width="860">
</p>

## Features

- **Four wallpaper kinds, one small engine**
  - **Shader:** Shadertoy-style GLSL or WGSL, rendered with Direct3D 11.
  - **Video:** `.mp4`, `.mkv`, `.webm`, `.mov` and more, decoded in hardware through Media Foundation.
  - **Image:** `.png`, `.jpg` and `.webp`, one picture or a slideshow from a folder, with an optional slow pan or zoom.
  - **Web:** an HTML file, a folder with `index.html`, or any URL, shown through WebView2.
- **Knows your hardware.**
  - Probes the GPU, its hardware video decoders, every monitor and the power state.
  - Places the machine in a tier (`low`, `mid`, `high`).
  - Warns before a wallpaper goes past what the tier handles well.
- **Gentle on battery and games.**
  - Pauses for full-screen apps, a locked session or a display that is off.
  - Pausing for maximized windows or on battery is optional.
  - A frame-time governor lowers quality when frames run late.
- **Live preview.** See a wallpaper in the settings window before applying it. You can adjust fit, size, position, colours, speed and render resolution per wallpaper.
- **Playlists and rules.** Change wallpapers on a timer, at a time of day or with the Windows light and dark mode, and pause, mute or switch them while a chosen program runs.
- **Easy to share.** Export a wallpaper as a `.zip`, and import one by dropping it on the settings window.
- **Made for tinkering.** Shaders can declare parameters, read pictures and react to sound, and a shader you are editing reloads on the desktop each time you save it.
- **Multi-monitor.** Set a different wallpaper on each monitor, the same on all, or one that spans them together.
- **English and Bahasa Indonesia.** Follows the Windows display language, or pick one in Settings.
- **Tray and CLI.** Switch and pause wallpapers from the tray, or script everything with `nouwallctl`.
- **Small and native.** One Rust binary, no Electron, no background services.

## Screenshots

| Monitors | Hardware |
|---|---|
| <img src="docs/assets/screenshots/monitors.png" alt="Monitor layout" width="420"> | <img src="docs/assets/screenshots/hardware.png" alt="Hardware tier" width="420"> |
| **Settings** | **Bahasa Indonesia** |
| <img src="docs/assets/screenshots/settings.png" alt="Settings" width="420"> | <img src="docs/assets/screenshots/library-id.png" alt="Library in Indonesian" width="420"> |

## Requirements

- Windows 10 or 11, 64-bit
- A GPU with Direct3D 11
- **WebView2 runtime** for web wallpapers and the settings window. It is built into Windows 11 and installed with Edge on Windows 10.
- **Media Foundation** for videos. On Windows 10 N editions, install the Media Feature Pack.

## Install

1. Download `nouwall-<version>-windows-x64.zip` from [Releases](https://github.com/BBguss/Nouwall/releases).
2. Extract it anywhere and run `nouwall.exe`.
3. The tray icon appears, and on first run the settings window opens. Ten sample wallpapers are already in the library.

To start nouwall when you sign in to Windows, turn on **Settings › General › Start with Windows**.

> The binaries are not code-signed yet, so SmartScreen may warn on first launch.
> Choose **More info › Run anyway**, or build from source.

### Updating from 0.1.0

Quit nouwall from the tray, extract the new zip and run its `nouwall.exe`. Your settings and library are in `%APPDATA%\nouwall` and are used as they are. Before 0.2.0 writes `config.toml` for the first time, it keeps the one of 0.1.0 as `config-0.1.0.toml` next to it.

You can go back to 0.1.0, but it does not know what is new in 0.2.0:

- The next time it saves its settings, playlists, schedules, app rules and hotkeys disappear from `config.toml`. When you change the placement of a wallpaper there, that wallpaper loses its tags, colours and parameters. Copy the folder `%APPDATA%\nouwall` first if you want to keep them.
- It does not list pictures and slideshows. Their files stay.
- **Start with Windows** starts the copy of 0.2.0 that ran last. Turn it off and on again in 0.1.0 to start that one.

## Hardware tiers

When nouwall starts, it maps the GPU to a tier using [`profiles.toml`](crates/nouwall-core/profiles.toml).
Each tier has a budget:

| Tier | Video up to | Shader fps | Render scale | Max shader cost |
|------|-------------|-----------:|-------------:|----------------:|
| low  | 1920×1080 @ 30 | 30 | 75%  | 2 |
| mid  | 2560×1440 @ 60 | 60 | 100% | 3 |
| high | 3840×2160 @ 60 | 144 | 100% | 5 |

Shaders run at up to 60 fps unless you raise the cap in **Settings**, and never faster than the monitor.

Here is what happens when a wallpaper goes past that budget, for example a 4K HEVC video on an Intel HD 620:

- nouwall explains why the wallpaper may not run well and asks for confirmation.
- A codec with no hardware decoder is flagged as critical.
- Warnings never lock you out. Confirm in the dialog, pass `--force` to `nouwallctl`, or turn them off in Settings.
- To override the tier, use **Hardware › Tier in use** or set `tier_override` in `config.toml`.

Is your GPU in the wrong tier? [Send a hardware report](https://github.com/BBguss/Nouwall/issues/new?template=hardware_report.yml).
It takes two minutes and helps everyone with the same laptop.

## Command line

`nouwallctl.exe` is the console companion and talks to the running engine:

```text
nouwallctl status [--json]           what every monitor shows, and why it is paused
nouwallctl probe [--json]            hardware, tier and decode capabilities
nouwallctl settings [library|playlists|monitors|hardware|settings|about]
nouwallctl settings library <id>     open the settings window with this wallpaper selected
nouwallctl pause | resume | toggle | reload | quit

nouwallctl list [--search TEXT] [--tag TAG] [--kind KIND] [--favourites] [--sort ORDER] [--reverse] [--json]
nouwallctl apply <id> [--monitor N] [--force]
nouwallctl import <file|folder>      add a video, shader, picture, web page, wallpaper folder or exported .zip
nouwallctl slideshow <folder> [--seconds N] [--shuffle] [--subfolders]
nouwallctl export <id> [file.zip]    save a wallpaper as a .zip to share
nouwallctl tag <id> [tag ...]        replace the tags of a wallpaper
nouwallctl favourite <id> [on|off]
nouwallctl params <id>               parameters of a shader
nouwallctl set <id> name=value ...   change them (name= puts back the default)

nouwallctl playlist [list]
nouwallctl playlist set <name> <id> ... [--every MINUTES] [--fade SECONDS] [--shuffle]
nouwallctl playlist apply <playlist> [--monitor N]
nouwallctl playlist remove <playlist>
nouwallctl next | previous [--monitor N]

nouwallctl still save | restore      keep the current frame as Windows wallpaper, or put the old one back
nouwallctl paths                     where config, library and log live
nouwallctl capture [folder]          save wallpaper windows as BMP (diagnostics)
```

In `list`, `*` marks the wallpaper of the primary monitor. `apply` exits with code 3 when warnings stop it and `--force` was not given.
The CLI uses the same language as the app.

## Configuration

| What | Where |
|------|-------|
| `config.toml`, user `profiles.toml`, library | `%APPDATA%\nouwall\` |
| Log, WebView2 data | `%LOCALAPPDATA%\nouwall\` |

```toml
[general]
language = "auto"          # auto | en | id
appearance = "dark"        # look of the settings window: dark | light | auto (as Windows)
fps_cap = 60
pause_on_fullscreen = true
pause_others = false       # a full-screen app pauses the other monitors too
pause_on_maximized = false
pause_on_battery = false
battery_saver = true       # halve the shader frame rate on battery
auto_downgrade = true      # lower render scale, then fps, when frames run late
mute = true
volume = 0.5
suppress_warnings = false
check_updates = false      # ask GitHub once a day for a newer release
still_on_quit = false      # keep the last frame as Windows wallpaper after quitting
crossfade = true           # fade between wallpapers; never on battery or low-tier devices
span = false               # one wallpaper over all monitors: the one of the primary monitor
sound_reaction = false     # let shaders react to the sound the computer plays
# tier_override = "mid"
```

### Playlists, schedule, app rules and hotkeys

These are sections of the same `config.toml`. nouwall reads the file again when you save it.
Wallpapers are named by their id, the first column of `nouwallctl list`.

```toml
[[playlist]]
id = "calm"
name = "Calm"
items = ["silk", "dunes", "bokeh"]
order = "shuffle"          # sequence | shuffle (nothing repeats before all were shown)
interval_minutes = 30      # 0 = only change by hand
fade_seconds = 1.0         # 0 = no fade, at most 10

# The first rule that matches wins; without a match the monitor shows what you applied.
[[schedule]]
from = "20:00"             # may cross midnight
to = "06:00"
playlist = "calm"          # or wallpaper = "starfield"

[[schedule]]
theme = "dark"             # light | dark, as set in Windows
days = ["sat", "sun"]      # optional, like every other condition
monitor = 1                # optional; without it the rule is for all monitors
wallpaper = "starfield"

[[app_rule]]
program = "obs64.exe"
action = "mute"            # pause | mute | switch
when = "running"           # running | focused

[[app_rule]]
program = "code.exe"
action = "switch"
when = "focused"
wallpaper = "contours"

[hotkeys]
enabled = false
next = "Ctrl+Alt+Shift+Right"
previous = "Ctrl+Alt+Shift+Left"
pause = "Ctrl+Alt+Shift+P"
```

A wallpaper you pick by hand stays until the next schedule rule starts.
Windows reports most Microsoft Store apps in front as `ApplicationFrameHost.exe`, so use `running` for them.

nouwall itself connects to the internet only when `check_updates` is on: once a day it
asks GitHub for the number of the latest release. The request says nothing about you or
your device, and nothing is downloaded or installed. Web wallpapers load whatever their
page needs.

## Making wallpapers

Each library entry is a folder with a `wallpaper.toml`. When you import a file, nouwall creates the folder for you. You can also import a folder: its own `wallpaper.toml` is used when it has one, otherwise its `index.html`, or its only video or shader.

```toml
title = "Aurora"
kind = "shader"          # shader | video | web | image
entry = "aurora.glsl"    # file inside the folder, or a URL for web
author = "you"
description = "Moving aurora bands"
shader_cost = 2          # 1 (light) .. 5 (heavy); compared with the tier budget

[display]                # optional, also set from the Library preview
fit = "cover"            # cover | contain | stretch | center (video and image)
zoom = 1.0               # 0.5 .. 2.0
pan_x = 0.0              # -1 .. 1 (video and image)
pan_y = 0.0
resolution = 1080        # render height; omit for native

[adjust]                 # optional
brightness = 1.0         # 0 .. 2, like contrast and saturation
contrast = 1.0
saturation = 0.8
dim = 0.2                # 0 .. 0.9
blur = 0.0               # 0 .. 5, percent of the monitor height; not for videos
```

A video can be slower or faster, and play only a part of the file in a loop:

```toml
[playback]
speed = 0.5              # 0.25 .. 4
start = 2.0              # seconds
end = 12.5               # omit for the end of the file
```

An image wallpaper can move slowly, and show a folder of pictures instead of one:

```toml
[motion]
style = "zoom"           # none | zoom | pan
amount = 0.08            # 0.02 .. 0.3 of the picture
seconds = 60             # there and back

[slideshow]
folder = "pictures"      # inside the wallpaper folder; "." is the folder itself
interval_seconds = 300   # at least 5
order = "shuffle"        # sequence | shuffle
subfolders = false
```

A slideshow uses up to 5,000 pictures. When its folder has more, it takes some from all over the folder, and others the next time it starts.

To share a wallpaper, use `nouwallctl export <id>`. The `.zip` holds the folder with your settings for it.

**GLSL** works like Shadertoy. Write `void mainImage(out vec4 fragColor, in vec2 fragCoord)` and use
`iResolution`, `iTime`, `iTimeDelta`, `iFrame`, `iMouse` and `iDate`.
`iChannel0..3` are pictures from the wallpaper folder, and `iAudio` is the sound; see below.
Buffers, cube maps and video channels are not supported.

`iTime` counts while the wallpaper is moving. To keep that smooth, `iTime` and `iFrame` start over from 0 after a pause
once four hours have passed, and after about nine hours even without one. That is after 10400π seconds,
so `sin(iTime * x)` does not jump when `x` has at most two decimals. The same goes for `u.time` in WGSL.

**WGSL** shaders define `fn main_image(frag_coord: vec2<f32>) -> vec4<f32>` and read the uniform `u`
(`u.resolution`, `u.time`, `u.mouse`, `u.time_delta`, `u.frame`, `u.date`).
Pictures are `channel0..3` with `channel0_sampler..channel3_sampler`, the sound is `nouwall.audio`.
See [`starfield.wgsl`](crates/nouwall/assets/shaders/starfield.wgsl).

**Parameters** let people change a shader without editing it. Declare them in comments, in GLSL and WGSL alike:

```glsl
// @param speed float 1.0 0.1..4.0 "Speed" "Kecepatan"
// @param tint color #3a7bd5 "Tint" "Warna"
// @param rain bool true "Rain" "Hujan"
// @param style choice 0 [Calm|Windy|Storm] "Style" "Gaya"
```

The texts are the English and the Indonesian label; both are optional. GLSL reads a parameter by its name
(`float`, `vec3`, `bool`, `int`), WGSL as a field of `p` (`p.speed`; a `bool` is an `i32` there).
Changed values are saved in the `[values]` table of `wallpaper.toml`.
[`silk.glsl`](crates/nouwall/assets/shaders/silk.glsl) and [`bokeh.wgsl`](crates/nouwall/assets/shaders/bokeh.wgsl) show how it looks in practice.

**Pictures:** a file named `iChannel0.png` (or `.jpg`, `.webp`) next to the shader is used for that channel.
Other names and options go into `wallpaper.toml`:

```toml
[[channel]]
index = 0
source = "noise.png"
filter = "nearest"       # linear | nearest
wrap = "clamp"           # repeat | clamp | mirror
flip = true              # first row at the bottom, like Shadertoy

[[channel]]
index = 1
source = "audio"         # the sound the computer plays
```

**Sound:** `iAudio` holds bass, mid, treble and the overall level, each from 0 to 1. A channel with
`source = "audio"` is 512 pixels wide with two rows: the spectrum up to 12 kHz, and a flat line where Shadertoy has the waveform.
Both stay silent until **Settings > General > Let shaders react to sound** is on (`sound_reaction`).
nouwall listens only while such a shader is visible, and neither stores nor sends what it hears.

**Live reload:** apply a shader, open its file in the library folder and save. The desktop shows the new version
a moment later. If it does not compile, the last good version stays and the settings window names the line.

**Web** wallpapers are ordinary pages. The mute setting silences them; the volume setting is for videos only.
The page receives `nouwall:pause` and `nouwall:resume` events. While it is paused, a picture of the page is shown and the page itself, including its timers, is suspended.
Use `requestAnimationFrame` instead of timers that run forever.

## Building from source

The repository is a Cargo workspace with two crates:

- **`nouwall-core`** is platform-independent: config, manifests, library, tiers, warning policy, pause rules, governor and i18n. It builds and tests on any OS with `cargo test -p nouwall-core`.
- **`nouwall`** is the Windows engine. It produces two binaries: `nouwall` (GUI and tray) and `nouwallctl` (console).

On Windows:

```powershell
cargo build --release
```

From Linux or macOS, use [cargo-xwin](https://github.com/rust-cross/cargo-xwin):

```sh
cargo xwin build --release --target x86_64-pc-windows-msvc
```

`scripts/dist.sh` packs the binaries, licenses and README into a release zip.
`scripts/make-icons.py` regenerates the app icon from the brand artwork in `docs/assets/brand/`.
`scripts/check-hlsl.ps1` checks that the shader compiler of Windows accepts the generated shaders.
`scripts/bench.ps1` measures a running nouwall (processor, memory, graphics card, handles) and compares two versions; `Get-Help scripts\bench.ps1 -Full` explains it.

## How it attaches to the desktop

nouwall sends the undocumented message `0x052C` to `Progman`. This makes Explorer create a `WorkerW` window between the static wallpaper and the icons.

- Before Windows 11 24H2, that `WorkerW` is a top-level window, and wallpapers become its children.
- On 24H2 and later, the icons (`SHELLDLL_DefView`) and that `WorkerW` with the static wallpaper are both children of `Progman`. nouwall places a layered child window between them: right below the icons, with `WorkerW` at the bottom. When Explorer changes this order, nouwall restores it.

When nouwall exits, it re-applies your static wallpaper.

> **Not yet verified:** the 24H2+ path is implemented but has only been tested on
> Windows 11 22H2. If wallpapers do not appear on 24H2 or later, please
> [open a bug report](https://github.com/BBguss/Nouwall/issues/new?template=bug_report.yml)
> with `nouwallctl probe` output and the log. The log line `desktop layout Raised` shows which path ran.

## Roadmap

- [x] Shader, video and web wallpapers
- [x] Hardware tiers and warnings
- [x] Live preview with per-wallpaper display options
- [x] English and Bahasa Indonesia
- [ ] Verified Windows 11 24H2 desktop layout
- [x] Shader texture channels (`iChannel0..3`) and sound
- [x] Playlists, schedule and app rules
- [ ] Code-signed releases and a winget package

## FAQ

<details>
<summary><b>Does it use a lot of CPU or battery?</b></summary>

Video is decoded on the GPU when the codec is supported. Shaders are capped by the tier's frame rate and render scale.
Everything pauses when a full-screen app is in front. To save more power, turn on **Pause on battery**.
</details>

<details>
<summary><b>Why does my wallpaper disappear after Explorer restarts?</b></summary>

nouwall notices when Explorer restarts and re-attaches within a few seconds.
If it does not, choose **Change wallpaper** in the tray menu, or run `nouwallctl reload`.
</details>

<details>
<summary><b>Can I use Wallpaper Engine or Shadertoy content?</b></summary>

Shadertoy shaders that use `mainImage`, the standard uniforms and picture channels work; put the pictures in the wallpaper folder.
Wallpaper Engine scene files are not supported. Their video and web wallpapers can usually be imported directly.
</details>

<details>
<summary><b>Why does a wallpaper show only a plain colour after a power cut?</b></summary>

nouwall does not start a wallpaper again by itself when it ended while that wallpaper was starting for the first time, because the wallpaper may be the reason.
It cannot tell a crash from a power cut or from being ended in the Task Manager, so a good wallpaper can be held back too.
Select it in the library and choose **Try again**, or apply it again.
</details>

<details>
<summary><b>Why was the last picture not kept when I quit?</b></summary>

**Keep the last picture** first makes a copy of your own Windows wallpaper, so that it can be put back.
When that file is on a network drive that does not answer, nouwall stops waiting after a few seconds and closes, and the last picture may not be kept.
A Windows wallpaper on a local drive avoids this.
</details>

## Contributing

Bug reports, GPU profiles, wallpapers, translations and code are all welcome.
Please read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md).
Report security issues privately as described in [SECURITY.md](SECURITY.md).

## License

nouwall is licensed under either the [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) license, at your option.
Unless you state otherwise, any contribution you submit is licensed under the same terms.
