//! From a checked shader to HLSL for Direct3D 11 (shader model 5.0), and what
//! the shader reads. Compiling the HLSL needs Windows and lives in the app crate.
//!
//! Registers: `b0` values of the frame, `b1` extras, `b2` parameters, `t0`-`t3`
//! and `s0`-`s3` channels.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use naga::back::hlsl;
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use naga::{Block, Expression, Function, Handle, Module, ResourceBinding, SampleLevel, Statement};

use crate::shader_source::{with_deep_stack, FullShader, ShaderError};
use crate::tr;

/// Textures a shader can read (`iChannel0` to `iChannel3`).
pub const CHANNELS: usize = 4;

const fn slot(group: u32, binding: u32) -> ResourceBinding {
    ResourceBinding { group, binding }
}

/// Where `shader_source` puts things. The position is the register.
const BUFFERS: [ResourceBinding; 3] = [slot(0, 0), slot(1, 0), slot(1, 1)];
const TEXTURES: [ResourceBinding; CHANNELS] = [slot(1, 2), slot(1, 3), slot(1, 4), slot(1, 5)];
const SAMPLERS: [ResourceBinding; CHANNELS] = [slot(1, 6), slot(1, 7), slot(1, 8), slot(1, 9)];

/// What a shader actually reads. Decides when a new frame is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reads {
    /// Time, frame counter or frame rate.
    pub time: bool,
    pub date: bool,
    pub mouse: bool,
    /// The sound levels (`iAudio`), not the spectrum texture.
    pub audio: bool,
    pub params: bool,
    pub channels: [bool; CHANNELS],
}

impl Reads {
    fn flags(&mut self) -> [&mut bool; 5 + CHANNELS] {
        let [a, b, c, d] = &mut self.channels;
        [&mut self.time, &mut self.date, &mut self.mouse, &mut self.audio, &mut self.params, a, b, c, d]
    }

    pub(crate) fn to_bits(mut self) -> u16 {
        self.flags().into_iter().rev().fold(0, |bits, on| bits << 1 | u16::from(*on))
    }

    pub(crate) fn from_bits(bits: u16) -> Self {
        let mut r = Self::default();
        r.flags().into_iter().enumerate().for_each(|(i, on)| *on = bits >> i & 1 == 1);
        r
    }

    /// The picture changes by itself, without any input.
    pub fn animated(&self) -> bool {
        self.time || self.date
    }
}

/// How to work around limits of the HLSL compiler, tried in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    /// Count iterations so the compiler does not try to prove that a loop ends.
    pub bound_loops: bool,
    /// Read textures at full size inside loops. With automatic mip levels the
    /// compiler has to unroll the loop, and may try for half a minute before it
    /// gives up.
    pub top_mip: bool,
}

pub(crate) fn validator() -> Validator {
    Validator::new(ValidationFlags::all(), Capabilities::empty())
}

/// A checked shader, ready to be written as HLSL.
pub struct Program {
    module: Module,
    info: ModuleInfo,
    reads: Reads,
    /// A texture is read inside a loop with an automatic mip level.
    looped: bool,
}

/// Look up which inputs are left in a compacted module.
fn reads(module: &Module) -> Reads {
    let bound = |b: ResourceBinding| module.global_variables.iter().find(|(_, v)| v.binding == Some(b)).map(|(h, _)| h);
    let mut r = Reads {
        params: bound(BUFFERS[2]).is_some(),
        channels: TEXTURES.map(|t| bound(t).is_some()),
        ..Default::default()
    };
    let mut read = |name: &str| match name {
        "iTime" | "iTimeDelta" | "iFrame" | "iFrameRate" | "time" | "time_delta" | "frame" | "frame_rate" => r.time = true,
        "iDate" | "date" => r.date = true,
        "iMouse" | "mouse" => r.mouse = true,
        "iAudio" | "audio" => r.audio = true,
        _ => {}
    };
    for block in BUFFERS[..2].iter().filter_map(|b| bound(*b)) {
        let members: Vec<&str> = match &module.types[module.global_variables[block].ty].inner {
            naga::TypeInner::Struct { members, .. } => members.iter().map(|m| m.name.as_deref().unwrap_or("")).collect(),
            _ => Vec::new(),
        };
        let functions = module.functions.iter().map(|(_, f)| f).chain(module.entry_points.iter().map(|e| &e.function));
        for f in functions {
            let is_block = |h: Handle<Expression>| matches!(f.expressions[h], Expression::GlobalVariable(g) if g == block);
            for (_, e) in f.expressions.iter() {
                match *e {
                    Expression::AccessIndex { base, index } if is_block(base) => read(members.get(index as usize).copied().unwrap_or("")),
                    // The whole block at once.
                    Expression::Load { pointer } if is_block(pointer) => members.iter().for_each(|m| read(m)),
                    _ => {}
                }
            }
        }
    }
    r
}

/// HLSL text and the name of its entry function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hlsl {
    pub code: String,
    pub entry: String,
}

impl Program {
    pub(crate) fn new(source: &FullShader, mut module: Module) -> Result<Self, Vec<ShaderError>> {
        source.validate(&module)?;
        // What is left afterwards is really used, which is what `reads` needs.
        naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
        let info = source.validate(&module)?;
        let reads = reads(&module);
        let looped = !looped_lookups(&module).is_empty();
        Ok(Self { module, info, reads, looped })
    }

    /// The forms worth trying, best first.
    pub fn variants(&self) -> [Variant; 2] {
        [false, true].map(|bound_loops| Variant { bound_loops, top_mip: self.looped })
    }

    pub fn reads(&self) -> Reads {
        self.reads
    }

    /// Write the shader for `ps_5_0`.
    pub fn hlsl(&self, variant: Variant) -> Result<Hlsl, String> {
        with_deep_stack(|| self.write(variant))?
    }

    fn write(&self, variant: Variant) -> Result<Hlsl, String> {
        let internal = |e: &dyn fmt::Display| tr!("cannot translate the shader: {e}", "shader tidak bisa diterjemahkan: {e}");
        let (module, info) = if variant.top_mip {
            let module = with_top_mip(self.module.clone());
            let info = validator().validate(&module).map_err(|e| internal(e.as_inner()))?;
            (Cow::Owned(module), Cow::Owned(info))
        } else {
            (Cow::Borrowed(&self.module), Cow::Borrowed(&self.info))
        };
        let mut options = hlsl::Options {
            shader_model: hlsl::ShaderModel::V5_0,
            fake_missing_bindings: false,
            restrict_indexing: true,
            force_loop_bounding: variant.bound_loops,
            ..Default::default()
        };
        for list in [&BUFFERS[..], &TEXTURES, &SAMPLERS] {
            for (register, binding) in (0..).zip(list) {
                let target = hlsl::BindTarget { space: 0, register, ..Default::default() };
                options.binding_map.insert(*binding, target);
            }
        }
        options.sampler_buffer_binding_map.insert(hlsl::SamplerIndexBufferKey { group: 1 }, hlsl::BindTarget::default());
        let mut code = String::new();
        let pipeline = hlsl::PipelineOptions::default();
        let written = hlsl::Writer::new(&mut code, &options, &pipeline).write(&module, &info, None).map_err(|e| internal(&e))?;
        let entry = match written.entry_point_names.into_iter().next() {
            Some(Ok(name)) => name,
            Some(Err(e)) => return Err(internal(&e)),
            None => return Err(internal(&"no entry point")),
        };
        let code = plain_samplers(&code);
        Ok(Hlsl { code: if variant.top_mip { level_zero(&code) } else { code }, entry })
    }
}

/// Expressions and calls inside the loops of a block, or anywhere in it when the
/// block itself runs in a loop.
fn in_loops(block: &Block, inside: bool, expressions: &mut Vec<Handle<Expression>>, calls: &mut HashSet<Handle<Function>>) {
    for statement in block {
        match statement {
            Statement::Emit(range) if inside => expressions.extend(range.clone()),
            Statement::Call { function, .. } if inside => drop(calls.insert(*function)),
            Statement::Block(b) => in_loops(b, inside, expressions, calls),
            Statement::If { accept, reject, .. } => [accept, reject].into_iter().for_each(|b| in_loops(b, inside, expressions, calls)),
            Statement::Switch { cases, .. } => cases.iter().for_each(|c| in_loops(&c.body, inside, expressions, calls)),
            Statement::Loop { body, continuing, .. } => [body, continuing].into_iter().for_each(|b| in_loops(b, true, expressions, calls)),
            _ => {}
        }
    }
}

/// Texture lookups with an automatic mip level that run inside a loop, also one
/// of a calling function. `None` stands for the entry point.
fn looped_lookups(module: &Module) -> Vec<(Option<Handle<Function>>, Handle<Expression>)> {
    let mut found = Vec::new();
    let mut calls = HashSet::new();
    let mut look = |at: Option<Handle<Function>>, f: &Function| {
        let mut expressions = Vec::new();
        in_loops(&f.body, at.is_some_and(|h| calls.contains(&h)), &mut expressions, &mut calls);
        let automatic = |e: &Handle<Expression>| {
            matches!(f.expressions[*e], Expression::ImageSample { level: SampleLevel::Auto | SampleLevel::Bias(_), .. })
        };
        found.extend(expressions.into_iter().filter(automatic).map(|e| (at, e)));
    };
    module.entry_points.iter().for_each(|e| look(None, &e.function));
    // A function comes after the ones it calls, so this sees every caller first.
    module.functions.iter().rev().for_each(|(h, f)| look(Some(h), f));
    found
}

fn with_top_mip(mut module: Module) -> Module {
    for (at, e) in looped_lookups(&module) {
        let f = match at {
            Some(h) => &mut module.functions[h],
            None => &mut module.entry_points[0].function,
        };
        if let Expression::ImageSample { level, .. } = &mut f.expressions[e] {
            *level = SampleLevel::Zero;
        }
    }
    module
}

/// naga looks samplers up in a Direct3D 12 heap. Shader model 5.0 has neither
/// heaps nor register spaces, so bind each sampler to its own register.
fn plain_samplers(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    for line in code.lines() {
        let heap = ["SamplerState nagaSamplerHeap[", "SamplerComparisonState nagaComparisonSamplerHeap[", "StructuredBuffer<uint> nagaGroup"];
        if heap.iter().any(|h| line.starts_with(h)) {
            continue;
        }
        let sampler = line.strip_prefix("static const SamplerState ").and_then(|rest| {
            let (name, value) = rest.split_once(" = nagaSamplerHeap[")?;
            let register = value.trim_end_matches([']', ';']).rsplit('[').next()?;
            Some(format!("SamplerState {name} : register(s{register});"))
        });
        out.push_str(sampler.as_deref().unwrap_or(line));
        out.push('\n');
    }
    out
}

/// naga writes `SampleLevelZero(s, uv)`, which only exists for comparisons.
/// Make it `SampleLevel(s, uv, 0.0)`, with an offset staying the last argument.
fn level_zero(code: &str) -> String {
    let mut parts = code.split(".SampleLevelZero(");
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        let (mut depth, mut commas) = (0, 0);
        let end = part.find(|c| {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                ',' if depth == 0 => commas += 1,
                _ => {}
            }
            depth < 0 || commas == 2
        });
        let end = end.unwrap_or(part.len());
        out += ".SampleLevel(";
        out += &part[..end];
        out += ", 0.0";
        out += &part[end..];
    }
    out
}

#[cfg(test)]
mod tests;
