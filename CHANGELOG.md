# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security

- A `wallpaper.toml` can only name files inside its own folder. Entries that point anywhere else are refused.

### Changed

- When quality was lowered because frames ran late, Nouwall now raises it again after a quiet period instead of staying low until a restart.
- Shaders are drawn with Direct3D 11 straight into the wallpaper window. Frames no longer travel through main memory, the app does not wait for the GPU, and the second graphics device is gone. wgpu is no longer part of the app, which roughly halves the size of the executables.
- Shaders are compiled in the background and the result is kept, so the next start does not compile them again.
- Shaders that do not move by themselves are drawn once instead of all the time.
- Errors in a shader point to the line in your own file.

### Fixed

- When the graphics driver restarts or is updated, wallpapers come back by themselves.
- A wallpaper that starts while another program covers the screen shows its first frame instead of staying black.
- Wallpapers no longer restart when a setting or their display options change, the charger is plugged in or out, or Windows reports a display change that does not concern their monitor.
- Each wallpaper stays with its monitor when the primary monitor changes, a monitor is unplugged or the order changes. Existing settings are taken over.
- A typo in `config.toml` no longer resets all settings: the last working settings stay active, the settings window says which line is wrong, and a broken file is always kept as `config.toml.bak` before it is replaced.
- Shaders that use `iDate` get the real local date and time.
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

[Unreleased]: https://github.com/BBguss/Nouwall/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/BBguss/Nouwall/releases/tag/v0.1.0
