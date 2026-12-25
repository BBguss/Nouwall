# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-25

### Security

- A `wallpaper.toml` can only name files inside its own folder. Entries that point anywhere else are refused.
- The settings window stays on its own page and accepts commands only from there.
- A web wallpaper from the library has an address of its own instead of `file://` and can only read files in its folder. It cannot open other pages. No web wallpaper, also from a web address you add, can open windows, download files or use the camera, microphone, location or notifications. What such a page had stored in the browser starts empty once.
- Shared `.zip` wallpapers are checked before anything reaches the library: file names, number and size of files, and no programs.
- A shader is checked for its size and nesting first, and compiled in a process of its own with a limit on time and memory. A shader that the compiler cannot take is an error with a line number and no longer ends Nouwall.

### Added

- Playlists: an ordered or shuffled list of wallpapers per monitor that changes on a timer or by hand. A shuffled list shows everything once before anything repeats, and continues where it was after a restart.
- A schedule: show a wallpaper or playlist at a time of day, on certain weekdays, or while Windows uses its light or dark mode.
- App rules: pause, mute or switch the wallpaper while a chosen program runs or is in front.
- `nouwallctl next` and `previous`, and optional global hotkeys for next, previous and pause. They are off by default, and Nouwall says so when another program already uses a combination.
- Shader parameters: a shader can declare numbers, colours, switches and choices. `nouwallctl params` and `set` show and change them.
- Live reload: after you save a shader that is on screen, the desktop shows the new version. The last good version stays on the screen until the new one works; if it does not, Nouwall names the line.
- Import from a `.zip` file, and export of any wallpaper as a `.zip` that others can import. Files can also be dropped on the settings window.
- Tags, favourites, search and sorting for the library in `nouwallctl list`, also by last use.
- The current frame can be kept as the normal Windows wallpaper, by hand (`nouwallctl still save`) or each time Nouwall is closed. The earlier wallpaper is remembered with a copy of the picture and can be put back, also when it was a plain colour or when its file is gone; a wallpaper you choose in Windows after that stays. While Windows shows a slideshow or Spotlight, or when the picture cannot be copied, Nouwall says so and leaves the wallpaper alone. The menu of a wallpaper does it for that one only.
- `nouwallctl settings` can name the screen to open, and a wallpaper to select in the library. When Nouwall is not running, it now starts it and opens the window; before, the window often stayed closed.
- `nouwallctl status [--json]`: what every monitor shows, where that comes from and why it is paused, with frame rate and frame times, what decodes a video, and the processor time and memory of the engine.
- Six new built-in wallpapers: Silk, Dunes, Contours, Bokeh, Day Sky and Strings. All are light enough for low-tier devices and have parameters. A wallpaper of yours with the same name keeps its folder; the new one is left out then.
- An optional check for new versions (Settings > General, off by default). It asks GitHub once a day and shows a link; nothing is downloaded or installed.
- Picture wallpapers (PNG, JPEG, WebP) with the same fit options as videos and an optional slow pan or zoom. A picture is decoded only as large as the monitor needs, and one that does not move costs nothing once it is drawn.
- Slideshows from a folder of pictures, in order or shuffled, with a fade between pictures. `nouwallctl next` and `previous` step through them when no playlist runs. Of more than 5,000 pictures it uses a selection from the whole folder. When the folder is on a drive that is away, the last picture stays and the slideshow goes on when the drive is back.
- Brightness, contrast, saturation and dimming per wallpaper, changed while it runs, and blur for everything but videos. A video with changed colours takes one more pass on the graphics card per frame; others do not pay for it.
- Pictures for shaders: files named `iChannel0` to `iChannel3` in the wallpaper folder, or any file named in `wallpaper.toml`, with a choice of filter and wrap mode. The preview shows them too.
- Speed (0.25x to 4x) and start and end of a video, changed while it plays. The cut part loops.
- A new wallpaper fades in over one second, or over the time set for the playlist. It can be switched off, and does not happen on battery or on low-tier devices. In every case the old wallpaper stays until the new one has a picture, so the desktop no longer turns black in between.
- One wallpaper over all monitors together (`span` in the settings). It is the wallpaper of the primary monitor, and it pauses when every monitor is covered.
- The library screen has search, tags, favourites, sorting and kinds, a menu for each wallpaper, small previews of every wallpaper, and shows how far an import is.
- A Playlists screen with one plan per monitor: change by interval, by time of day or with the Windows theme. Drag or use the arrow keys to change the order; Save applies it.
- Tabs next to the preview for the parameters, colours, speed, cut and position of a wallpaper. Changes show in the preview first and on the desktop after Save.
- A Source tab for shaders: open the file in your own editor, see when it was reloaded and which line has an error.
- App rules and power saving have their own tab in Settings, with the programs that are open to choose from.
- A full-screen app can pause the wallpapers on the other monitors too (Settings > App rules, off by default).
- Hotkeys can be recorded in Settings. They stay off until you switch them on.
- A light look for the settings window, or the same as Windows (Settings > General). Dark stays the default.
- A Performance tab under Hardware: frame rate, frame time and late frames for every monitor, the load of Nouwall itself, what decodes a video, and why a wallpaper is paused or slow.
- Shaders can react to the sound the computer plays: `iAudio` has levels for bass, mid, treble and everything, and a channel with `source = "audio"` has the loudness of 512 frequency bands. The sound itself is never handed to a shader. It is off by default (Settings > General), listens only while such a shader is visible, and stores nothing.

### Changed

- When quality was lowered because frames ran late, Nouwall now raises it again after a quiet period instead of staying low until a restart.
- Shaders are drawn with Direct3D 11 straight into the wallpaper window. Frames no longer travel through main memory, the app does not wait for the GPU, and the second graphics device is gone. wgpu is no longer part of the app, which roughly halves the size of the executables.
- Shaders are compiled in the background and the result is kept, so the next start does not compile them again.
- Shaders that do not move by themselves are drawn once instead of all the time.
- Errors in a shader point to the line in your own file.
- A wallpaper that ended Nouwall while it started for the first time is not started again by itself. It keeps its place; "Try again" in the settings or applying it again starts it.
- Videos share one graphics device with the other wallpapers, and monitors that show the same video share one decoder. New frames are shown without waiting for the screen.
- A paused video gives back its decoder after a minute, or at once when the session is locked or the display is off. The picture stays and the video goes on where it stopped.
- A paused web page goes to sleep behind a picture of itself and gives back most of its memory. It wakes up behind that picture, so nothing flashes.
- Mute silences everything on a web page and works at once. The volume setting now says that it is for videos only; a page sets its own volume.
- Nouwall wakes up less often. Windows reports when other windows and the power source change, so there is one check per second instead of two, one in five seconds while you paused the wallpapers, and one per minute while the session is locked or the display is off. While every wallpaper is paused and the settings window is closed, it runs in the efficiency mode of Windows.
- When video memory or main memory runs short, Nouwall draws shaders with fewer pixels, releases the decoders of paused videos at once and lets web pages use less.
- Nouwall starts with less work: the wallpaper comes before the tray icon, the hardware check opens the graphics card once instead of three times, and Media Foundation is only loaded when the library has a video, away from the wallpaper.
- The Monitors screen has a choice of one wallpaper per monitor, the same on all of them, or one picture across all of them.
- Small text, focus marks and the keyboard order of the settings window are easier to follow, and messages are announced to screen readers.
- Importing a folder uses its own `wallpaper.toml` when it has one. A folder with a single video or shader can be imported too.
- A shader or picture that stays paused gives back its pictures and blur textures, and the colour step costs nothing while all colours are neutral.
- The settings window costs less while it is open: the preview draws about 20 frames a second, also of web wallpapers, and rests while the window is behind others, minimised or not used for half a minute. The other screens are only drawn again when something on them changes.
- A muted video leaves out its sound track instead of playing it silently.

### Fixed

- A fullscreen or maximized window pauses the wallpaper on its own monitor even while you work on another one.
- 120 and 144 fps for shaders now have an effect on high-tier devices. Rates above the limit of the device tier can no longer be chosen.
- When the graphics driver restarts or is updated, wallpapers and the preview of a shader come back by themselves.
- A paused web wallpaper stays on the screen instead of disappearing.
- A change made by hand in `config.toml` is no longer lost when a setting is saved in the same moment; both changes stay.
- Deleting a wallpaper that is on a monitor takes it off first, and then removes its folder as a whole or not at all.
- A web wallpaper whose browser process ends starts again by itself.
- Colours of a web wallpaper are no longer applied twice to frames inside the page.
- A video that stops working after the start says why. When Windows has no decoder for a video, Nouwall says so before the wallpaper is applied.
- A wallpaper that starts while another program covers the screen shows its first frame instead of staying black.
- Wallpapers no longer restart when a setting or their display options change, the charger is plugged in or out, or Windows reports a display change that does not concern their monitor.
- Each wallpaper stays with its monitor when the primary monitor changes, a monitor is unplugged or the order changes. Existing settings are taken over.
- The first change to a `config.toml` from 0.1.0 keeps the old file as `config-0.1.0.toml` next to it.
- A typo in `config.toml` no longer resets all settings: the last working settings stay active, the settings window says which line is wrong, and a broken file is always kept as `config.toml.bak` before it is replaced.
- Shaders that use `iDate` get the real local date and time.
- A change to a wallpaper is no longer lost when Nouwall writes something else about it in the same moment.
- Wallpapers keep moving while the import dialog is open and while files are copied. A failed import leaves nothing behind in the library.
- Shaders stay smooth when they run for days: `iTime` starts over now and then, see the README.
- Wallpapers keep moving while the settings window loads pictures and videos from a slow drive.
- The settings window fits small and scaled screens, and keeps its size when it moves to a monitor with another scale.
- The preview of a web wallpaper has the same layout as on the desktop when Windows scales the monitor, and a page that asks for the pixel ratio draws only as many pixels as are shown.
- Dialogs in the settings window work with the keyboard: focus stays inside and starts on the safe choice, Escape cancels, Enter adds a web page.
- Closing Nouwall leaves the Windows background as you set it: it no longer replaces a plain colour or a picture whose file is gone, and no longer ends a slideshow or Spotlight.
- Closing Nouwall no longer waits for other programs that hang, and does not touch the desktop when Windows signs out. The log says how long each step of closing took.
- Nouwall keeps running when signing out of Windows is cancelled.
- Starting Nouwall while an earlier one is still closing waits for it and then starts. Before, nothing happened. If the earlier one does not end, Nouwall says so.
- On Windows 11 24H2 and later, wallpapers are placed right below the desktop icons and above the static wallpaper, which could cover them before, and are put back when Explorer changes that order. This is written from public descriptions and not tested on 24H2 yet.
- `nouwallctl capture` and the frame kept as Windows wallpaper show what is on each monitor while a wallpaper changes, with one picture per monitor.
- "Start with Windows" keeps working after the nouwall folder was moved or a new version was unpacked elsewhere: it follows the copy you start.
- A repeated error no longer fills the log file: the same message is written at most once a minute, and the log is rotated while Nouwall runs.

## [0.1.0] - 2026-10-18

First public release.

### Added

- Shader wallpapers: Shadertoy-style GLSL and WGSL, rendered with wgpu.
- Video wallpapers with hardware decoding through Media Foundation.
- Web wallpapers (HTML file, folder or URL) through WebView2.
- Hardware probe (GPU, VRAM, hardware decoders, monitors, power) and `low` / `mid` / `high` tiers from `profiles.toml`.
- Warnings before applying a wallpaper the device may not handle well, with a confirmation dialog and `--force` on the CLI.
- Pausing on full-screen apps, session lock and display off; optional pausing on maximized windows and battery.
- Frame-time governor that lowers render scale, then frame rate.
- Settings window with a live preview and per-wallpaper display options (fit, size, position, render resolution).
- Per-monitor wallpapers and a scaled monitor layout view.
- Tray menu and `nouwallctl` command-line companion.
- English and Bahasa Indonesia for the UI, tray, CLI and warnings, following the Windows display language by default.
- App icon embedded in the executables.

[Unreleased]: https://github.com/BBguss/Nouwall/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/BBguss/Nouwall/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/BBguss/Nouwall/releases/tag/v0.1.0
