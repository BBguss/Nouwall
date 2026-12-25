//! Pictures a shader reads as `iChannel0` to `iChannel3`, decoded on a worker
//! thread and no larger than the monitor.

use std::path::Path;
use std::sync::mpsc::Receiver;

use nouwall_core::channels::{Bound, Filter, Input, Wrap};
use nouwall_core::picture::{self, Picture};
use nouwall_core::shader::CHANNELS;
use nouwall_core::sound::{self, Sound};

use super::gpu::{Edge, Gpu, PixelFormat, Sampler, Texture};
use crate::util::spawn_worker;

pub type Inputs = [Option<Bound>; CHANNELS];

/// What a shader reads as one of its channels.
#[derive(Clone)]
pub struct Channel {
    pub texture: Texture,
    pub sampler: Sampler,
}

/// Channel number and picture. The other end hangs up after the last one.
pub type Loading = Receiver<(usize, Result<Picture, String>)>;

/// Start to decode the pictures of the channels in `reads`.
pub fn load(inputs: &Inputs, reads: [bool; CHANNELS], longest: u32) -> std::io::Result<Loading> {
    let (tx, rx) = std::sync::mpsc::channel();
    let files: Vec<_> = inputs
        .iter()
        .enumerate()
        .filter(|(i, _)| reads[*i])
        .filter_map(|(i, b)| match &b.as_ref()?.input {
            Input::Image { path, flip } => Some((i, path.clone(), *flip)),
            Input::Audio => None,
        })
        .collect();
    if !files.is_empty() {
        spawn_worker("shader pictures", move || {
            // Hangs up when the wallpaper was closed in the meantime.
            let _ = files.into_iter().try_for_each(|(i, path, flip)| tx.send((i, decode(&path, flip, longest))));
        })?;
    }
    Ok(rx)
}

fn decode(path: &Path, flip: bool, longest: u32) -> Result<Picture, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut p = picture::load(path, |source| picture::within(source, longest)).map_err(|e| format!("{name}: {e}"))?;
    if flip {
        p.flip_rows();
    }
    Ok(p)
}

fn sampler(b: &Bound) -> Sampler {
    let edge = match b.wrap {
        Wrap::Repeat => Edge::Repeat,
        Wrap::Clamp => Edge::Clamp,
        Wrap::Mirror => Edge::Mirror,
    };
    Sampler { nearest: b.filter == Filter::Nearest, edge }
}

/// The channels a shader reads the sound from.
pub fn sounds(inputs: &Inputs, reads: [bool; CHANNELS]) -> impl Iterator<Item = (usize, &Bound)> {
    let is_sound = |b: &&Bound| b.input == Input::Audio;
    inputs.iter().enumerate().filter(move |(i, _)| reads[*i]).filter_map(move |(i, b)| Some((i, b.as_ref().filter(is_sound)?)))
}

/// A channel with the spectrum and the waveform. It begins silent.
pub fn connect_sound(gpu: &Gpu, input: &Bound) -> windows::core::Result<Channel> {
    let texture = gpu.texture((sound::WIDTH as u32, 2), PixelFormat::R8, false)?;
    let c = Channel { texture, sampler: Sampler { edge: Edge::Clamp, ..sampler(input) } };
    write_sound(gpu, &c, &Sound::default())?;
    Ok(c)
}

pub fn write_sound(gpu: &Gpu, c: &Channel, s: &Sound) -> windows::core::Result<()> {
    gpu.upload(&c.texture, &s.pixels, sound::WIDTH as u32)
}

pub fn connect(gpu: &Gpu, input: &Bound, p: &Picture) -> windows::core::Result<Channel> {
    let sampler = sampler(input);
    let texture = gpu.texture((p.width, p.height), PixelFormat::Rgba8, !sampler.nearest)?;
    gpu.upload(&texture, &p.rgba, p.width * 4)?;
    Ok(Channel { texture, sampler })
}
