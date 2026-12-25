//! Shader parameters: named values a shader author declares and a user can
//! change without touching the code.
//!
//! In the shader source, one comment line per parameter:
//!
//! ```glsl
//! // @param speed float 1.0 0.1..3.0 "Speed" "Kecepatan"
//! // @param tint color #3a7bd5 "Tint" "Warna"
//! // @param rain bool true "Rain" "Hujan"
//! // @param style choice 0 [Calm|Windy|Storm] "Style" "Gaya"
//! ```
//!
//! or in `wallpaper.toml` as `[[param]]` tables. GLSL reads them by name
//! (`float`, `vec3`, `bool`, `int`), WGSL as fields of `p` (a `bool` is an
//! `i32` there). Changed values are stored under `[values]` in `wallpaper.toml`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::shader_source::ShaderLang;
use crate::tr;

pub const MAX_PARAMS: usize = 32;
const MAX_CHOICES: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
pub enum ParamKind {
    Float { default: f32, min: f32, max: f32 },
    /// Default as `#rrggbb`.
    Color { default: String },
    Bool { default: bool },
    /// Default is the position in `options`.
    Choice { default: usize, options: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    /// Identifier in the shader.
    pub name: String,
    /// Text shown to the user; the name when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Indonesian version of `label`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label_id: String,
    #[serde(flatten)]
    pub kind: ParamKind,
}

/// A saved value. Its type is checked against the declaration when it is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

pub type Values = BTreeMap<String, ParamValue>;

/// A parameter value ready for the shader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resolved {
    Float(f32),
    Color([f32; 3]),
    Int(i32),
}

/// A `@param` line that could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParamError {
    /// 1-based line in the shader file, 0 for the manifest.
    pub line: u32,
    pub message: String,
}

pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([(n >> 16) & 255, (n >> 8) & 255, n & 255].map(|c| c as f32 / 255.0))
}

fn valid_name(name: &str) -> bool {
    const TAKEN: &[&str] = &[
        "main", "mainImage", "main_image", "iTime", "iTimeDelta", "iFrame", "iMouse", "iDate", "iResolution", "iAudio", "iSampleRate",
        "iChannelTime", "iChannelResolution", "iChannel0", "iChannel1", "iChannel2", "iChannel3", "u", "p", "x", "fragColor", "fragCoord",
        "float", "int", "bool", "vec2", "vec3", "vec4", "mat2", "mat3", "mat4", "if", "else", "for", "while", "return", "in", "out", "const",
        "uniform", "layout", "struct", "void", "fn", "let", "var", "loop", "true", "false", "sample", "texture", "sampler", "mix", "sin", "cos",
    ];
    let mut chars = name.chars();
    name.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.contains("__")
        && !name.starts_with("gl_")
        && !name.starts_with("nouwall")
        && !TAKEN.contains(&name)
}

impl Param {
    /// Text for the settings page in the active language.
    pub fn text(&self) -> &str {
        if crate::i18n::current() == crate::Lang::Id && !self.label_id.is_empty() {
            &self.label_id
        } else if !self.label.is_empty() {
            &self.label
        } else {
            &self.name
        }
    }

    fn check(&self) -> Result<(), String> {
        if !valid_name(&self.name) {
            return Err(format!("\"{}\" cannot be used as a parameter name", self.name));
        }
        match &self.kind {
            ParamKind::Float { default, min, max } => {
                if ![default, min, max].iter().all(|v| v.is_finite()) || min >= max || default < min || default > max {
                    return Err(format!("{}: the default must lie inside min..max", self.name));
                }
            }
            ParamKind::Color { default } => {
                parse_color(default).ok_or_else(|| format!("{}: a colour is written #rrggbb", self.name))?;
            }
            ParamKind::Bool { .. } => {}
            ParamKind::Choice { default, options } => {
                if options.is_empty() || options.len() > MAX_CHOICES || *default >= options.len() {
                    return Err(format!("{}: the default must be a position in the list of options", self.name));
                }
            }
        }
        Ok(())
    }

    pub fn default_value(&self) -> Resolved {
        match &self.kind {
            ParamKind::Float { default, .. } => Resolved::Float(*default),
            ParamKind::Color { default } => Resolved::Color(parse_color(default).unwrap_or_default()),
            ParamKind::Bool { default } => Resolved::Int(i32::from(*default)),
            ParamKind::Choice { default, .. } => Resolved::Int(*default as i32),
        }
    }

    /// The value to use for a saved one: clamped, or the default when it does
    /// not fit the declaration.
    pub fn resolve(&self, value: Option<&ParamValue>) -> Resolved {
        let number = match value {
            Some(ParamValue::Float(f)) => Some(*f),
            Some(ParamValue::Int(i)) => Some(*i as f64),
            _ => None,
        };
        let fitting = match (&self.kind, value) {
            (ParamKind::Float { min, max, .. }, _) => {
                number.filter(|n| n.is_finite()).map(|n| Resolved::Float((n as f32).clamp(*min, *max)))
            }
            (ParamKind::Color { .. }, Some(ParamValue::Text(s))) => parse_color(s).map(Resolved::Color),
            (ParamKind::Bool { .. }, Some(ParamValue::Bool(b))) => Some(Resolved::Int(i32::from(*b))),
            (ParamKind::Choice { options, .. }, Some(ParamValue::Text(s))) => {
                options.iter().position(|o| o.eq_ignore_ascii_case(s)).map(|i| Resolved::Int(i as i32))
            }
            (ParamKind::Choice { options, .. }, _) => {
                number.filter(|n| *n >= 0.0 && (*n as usize) < options.len()).map(|n| Resolved::Int(n as i32))
            }
            _ => None,
        };
        fitting.unwrap_or_else(|| self.default_value())
    }

    /// Read a value typed on the command line.
    pub fn parse_value(&self, text: &str) -> Result<ParamValue, String> {
        let text = text.trim();
        match &self.kind {
            ParamKind::Float { min, max, .. } => match text.parse::<f64>() {
                Ok(v) if v >= f64::from(*min) && v <= f64::from(*max) => Ok(ParamValue::Float(v)),
                _ => Err(tr!("{}: a number from {} to {}", "{}: angka dari {} sampai {}", self.name, min, max)),
            },
            ParamKind::Color { .. } => match parse_color(text) {
                Some(_) => Ok(ParamValue::Text(text.to_ascii_lowercase())),
                None => Err(tr!("{}: a colour such as #3a7bd5", "{}: warna seperti #3a7bd5", self.name)),
            },
            ParamKind::Bool { .. } => match text.to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => Ok(ParamValue::Bool(true)),
                "false" | "off" | "no" | "0" => Ok(ParamValue::Bool(false)),
                _ => Err(tr!("{}: on or off", "{}: on atau off", self.name)),
            },
            ParamKind::Choice { options, .. } => options
                .iter()
                .position(|o| o.eq_ignore_ascii_case(text))
                .or_else(|| text.parse::<usize>().ok().filter(|i| *i < options.len()))
                .map(|i| ParamValue::Text(options[i].clone()))
                .ok_or_else(|| tr!("{}: one of {}", "{}: salah satu dari {}", self.name, options.join(", "))),
        }
    }

    /// Whether a value from the settings page fits this parameter.
    pub fn accepts(&self, value: &ParamValue) -> bool {
        match (&self.kind, value) {
            (ParamKind::Float { min, max, .. }, ParamValue::Float(f)) => *f >= f64::from(*min) && *f <= f64::from(*max),
            (ParamKind::Float { min, max, .. }, ParamValue::Int(i)) => *i as f64 >= f64::from(*min) && *i as f64 <= f64::from(*max),
            (ParamKind::Color { .. }, ParamValue::Text(s)) => parse_color(s).is_some(),
            (ParamKind::Bool { .. }, ParamValue::Bool(_)) => true,
            (ParamKind::Choice { options, .. }, ParamValue::Text(s)) => options.iter().any(|o| o.eq_ignore_ascii_case(s)),
            (ParamKind::Choice { options, .. }, ParamValue::Int(i)) => usize::try_from(*i).is_ok_and(|i| i < options.len()),
            _ => false,
        }
    }
}

/// Take the next `"quoted"` text off the front.
fn quoted(rest: &str) -> Option<(String, &str)> {
    let r = rest.trim_start().strip_prefix('"')?;
    let end = r.find('"')?;
    Some((r[..end].trim().to_string(), &r[end + 1..]))
}

fn word(rest: &str) -> Option<(&str, &str)> {
    let r = rest.trim_start();
    let end = r.find(char::is_whitespace).unwrap_or(r.len());
    (end > 0).then(|| (&r[..end], &r[end..]))
}

fn parse_line(rest: &str) -> Result<Param, String> {
    let usage = || "expected: @param name float|color|bool|choice default ... \"Label\"".to_string();
    let (name, rest) = word(rest).ok_or_else(usage)?;
    let (kind, rest) = word(rest).ok_or_else(usage)?;
    let (default, mut rest) = word(rest).ok_or_else(usage)?;
    let kind = match kind {
        "float" => {
            let number = |s: &str| s.trim().parse::<f32>().map_err(|_| format!("{name}: \"{s}\" is not a number"));
            let (range, r) = word(rest).ok_or_else(|| format!("{name}: a range such as 0.0..1.0 is missing"))?;
            rest = r;
            let (min, max) = range.split_once("..").ok_or_else(|| format!("{name}: a range such as 0.0..1.0 is missing"))?;
            ParamKind::Float { default: number(default)?, min: number(min)?, max: number(max)? }
        }
        "color" | "colour" => ParamKind::Color { default: default.to_ascii_lowercase() },
        "bool" => ParamKind::Bool { default: default.parse().map_err(|_| format!("{name}: the default must be true or false"))? },
        "choice" => {
            let open = rest.trim_start().strip_prefix('[').ok_or_else(|| format!("{name}: options such as [One|Two] are missing"))?;
            let end = open.find(']').ok_or_else(|| format!("{name}: the list of options is not closed"))?;
            rest = &open[end + 1..];
            let options = open[..end].split('|').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
            ParamKind::Choice { default: default.parse().map_err(|_| format!("{name}: the default must be a position, starting at 0"))?, options }
        }
        other => return Err(format!("{name}: unknown type \"{other}\" (float, color, bool or choice)")),
    };
    let (label, rest) = quoted(rest).unwrap_or_default();
    let label_id = quoted(rest).map(|(l, _)| l).unwrap_or_default();
    Ok(Param { name: name.into(), label, label_id, kind })
}

/// Parameters declared in `source`, then the ones in the manifest (which
/// replace a declaration of the same name). Unusable ones are reported.
pub fn collect(source: &str, manifest: &[Param]) -> (Vec<Param>, Vec<ParamError>) {
    let mut out: Vec<Param> = Vec::new();
    let mut errors = Vec::new();
    let mut add = |line: u32, p: Result<Param, String>, replace: bool, errors: &mut Vec<ParamError>| {
        let checked = p.and_then(|p| p.check().map(|_| p)).and_then(|p| match out.iter().position(|o| o.name == p.name) {
            Some(i) if replace => {
                out[i] = p;
                Ok(())
            }
            Some(_) => Err(format!("{} is declared twice", p.name)),
            None if out.len() >= MAX_PARAMS => Err(format!("more than {MAX_PARAMS} parameters")),
            None => {
                out.push(p);
                Ok(())
            }
        });
        if let Err(message) = checked {
            errors.push(ParamError { line, message });
        }
    };
    for (i, line) in source.lines().enumerate() {
        let Some(comment) = line.trim_start().strip_prefix("//") else { continue };
        if let Some(rest) = comment.trim_start().strip_prefix("@param") {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                add(i as u32 + 1, parse_line(rest), false, &mut errors);
            }
        }
    }
    for p in manifest {
        add(0, Ok(p.clone()), true, &mut errors);
    }
    (out, errors)
}

/// Uniform block members and their byte offsets. Colours first, each padded to
/// 16 bytes, then the 4-byte values: the same layout in std140 and WGSL.
fn layout(params: &[Param]) -> (Vec<(usize, &Param)>, usize) {
    let is_color = |p: &&Param| matches!(p.kind, ParamKind::Color { .. });
    let mut at = 0;
    let mut out = Vec::with_capacity(params.len());
    for p in params.iter().filter(is_color) {
        out.push((at, p));
        at += 16;
    }
    for p in params.iter().filter(|p| !is_color(p)) {
        out.push((at, p));
        at += 4;
    }
    (out, at.next_multiple_of(16).max(16))
}

/// Shader code that declares the parameters; ends with a newline and is empty
/// without parameters.
pub fn declaration(params: &[Param], lang: ShaderLang) -> String {
    if params.is_empty() {
        return String::new();
    }
    let (members, _) = layout(params);
    let mut fields = String::new();
    let mut after = String::new();
    for (i, (_, p)) in members.iter().enumerate() {
        let n = &p.name;
        match (lang, &p.kind) {
            (ShaderLang::Glsl, ParamKind::Color { .. }) => fields += &format!(" vec3 {n}; float nouwall_pad{i};"),
            (ShaderLang::Glsl, ParamKind::Float { .. }) => fields += &format!(" float {n};"),
            (ShaderLang::Glsl, ParamKind::Choice { .. }) => fields += &format!(" int {n};"),
            (ShaderLang::Glsl, ParamKind::Bool { .. }) => {
                fields += &format!(" int nouwall_bool_{n};");
                after += &format!("#define {n} (nouwall_bool_{n} != 0)\n");
            }
            (ShaderLang::Wgsl, ParamKind::Color { .. }) => fields += &format!(" {n}: vec3<f32>, nouwall_pad{i}: f32,"),
            (ShaderLang::Wgsl, ParamKind::Float { .. }) => fields += &format!(" {n}: f32,"),
            (ShaderLang::Wgsl, ParamKind::Choice { .. } | ParamKind::Bool { .. }) => fields += &format!(" {n}: i32,"),
        }
    }
    match lang {
        ShaderLang::Glsl => format!("layout(std140, set = 1, binding = 1) uniform NouwallParams {{{fields} }};\n{after}"),
        ShaderLang::Wgsl => format!("struct NouwallParams {{{fields} }};\n@group(1) @binding(1) var<uniform> p: NouwallParams;\n"),
    }
}

/// The parameters as constants with the user's values.
pub fn constants(params: &[Param], values: &Values, lang: ShaderLang) -> String {
    let mut out = String::new();
    let (mut fields, mut list) = (String::new(), Vec::new());
    for p in params {
        let n = &p.name;
        // {:?} always writes a decimal point.
        let (glsl, wgsl, value) = match p.resolve(values.get(n)) {
            Resolved::Float(f) => ("float", "f32", format!("{f:?}")),
            Resolved::Color([r, g, b]) => ("vec3", "vec3<f32>", format!("({r:?}, {g:?}, {b:?})")),
            Resolved::Int(i) if matches!(p.kind, ParamKind::Bool { .. }) && lang == ShaderLang::Glsl => ("bool", "i32", (i != 0).to_string()),
            Resolved::Int(i) => ("int", "i32", i.to_string()),
        };
        let color = value.starts_with('(');
        match lang {
            ShaderLang::Glsl => out += &format!("const {glsl} {n} = {}{value};\n", if color { glsl } else { "" }),
            ShaderLang::Wgsl => {
                fields += &format!(" {n}: {wgsl},");
                list.push(format!("{}{value}", if color { wgsl } else { "" }));
            }
        }
    }
    if !list.is_empty() {
        out = format!("struct NouwallParams {{{fields} }};\nconst p = NouwallParams({});\n", list.join(", "));
    }
    out
}

/// Contents of the uniform buffer behind [`declaration`].
pub fn pack(params: &[Param], values: &Values) -> Vec<u8> {
    let (members, size) = layout(params);
    let mut out = vec![0u8; size];
    for (at, p) in members {
        match p.resolve(values.get(&p.name)) {
            Resolved::Float(f) => out[at..at + 4].copy_from_slice(&f.to_le_bytes()),
            Resolved::Int(i) => out[at..at + 4].copy_from_slice(&i.to_le_bytes()),
            Resolved::Color(c) => {
                for (k, v) in c.iter().enumerate() {
                    out[at + k * 4..at + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "// Rain
// @param speed float 1.5 0.1..3.0 \"Speed\" \"Kecepatan\"
//@param tint colour #FF8000 \"Tint\"
   // @param rain bool true
// @param style choice 1 [Calm | Windy|Storm] \"Style\"
// @parameter is not a declaration
void mainImage(out vec4 c, in vec2 p) {}
";

    fn params() -> Vec<Param> {
        let (p, e) = collect(SRC, &[]);
        assert_eq!(e, []);
        p
    }

    #[test]
    fn declarations_in_comments() {
        let p = params();
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["speed", "tint", "rain", "style"]);
        assert_eq!(p[0].kind, ParamKind::Float { default: 1.5, min: 0.1, max: 3.0 });
        assert_eq!((p[0].label.as_str(), p[0].label_id.as_str()), ("Speed", "Kecepatan"));
        assert_eq!(p[2].text(), "rain");
        assert_eq!(p[3].kind, ParamKind::Choice { default: 1, options: vec!["Calm".into(), "Windy".into(), "Storm".into()] });
    }

    #[test]
    fn mistakes_name_the_line() {
        let src = "// @param\n// @param a float 2 0..1\n// @param b float 1\n// @param c color red\n// @param d choice 5 [A|B]\n// @param iTime float 0 0..1\n// @param e bool maybe\n// @param f vec2 1\n// @param ok bool true\n// @param ok bool false";
        let (p, e) = collect(src, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!(e.iter().map(|e| e.line).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 8, 10]);
    }

    #[test]
    fn manifest_adds_and_replaces() {
        let toml = "[[param]]\nname = \"speed\"\nkind = \"float\"\ndefault = 1.0\nmin = 0.0\nmax = 9.0\n[[param]]\nname = \"glow\"\nkind = \"bool\"\ndefault = false\nlabel = \"Glow\"\n";
        #[derive(Deserialize)]
        struct T {
            param: Vec<Param>,
        }
        let t: T = toml::from_str(toml).unwrap();
        let (p, e) = collect(SRC, &t.param);
        assert_eq!(e, []);
        assert_eq!(p[0].kind, ParamKind::Float { default: 1.0, min: 0.0, max: 9.0 });
        assert_eq!(p.last().unwrap().name, "glow");
    }

    #[test]
    fn values_are_clamped_or_replaced_by_the_default() {
        let p = params();
        assert_eq!(p[0].resolve(None), Resolved::Float(1.5));
        assert_eq!(p[0].resolve(Some(&ParamValue::Int(9))), Resolved::Float(3.0));
        assert_eq!(p[0].resolve(Some(&ParamValue::Float(f64::NAN))), Resolved::Float(1.5));
        assert_eq!(p[0].resolve(Some(&ParamValue::Text("x".into()))), Resolved::Float(1.5));
        assert_eq!(p[1].resolve(Some(&ParamValue::Text("#0000ff".into()))), Resolved::Color([0.0, 0.0, 1.0]));
        assert_eq!(p[2].resolve(Some(&ParamValue::Bool(false))), Resolved::Int(0));
        assert_eq!(p[3].resolve(Some(&ParamValue::Text("storm".into()))), Resolved::Int(2));
        assert_eq!(p[3].resolve(Some(&ParamValue::Int(7))), Resolved::Int(1));
    }

    #[test]
    fn command_line_values() {
        let p = params();
        assert_eq!(p[0].parse_value("2"), Ok(ParamValue::Float(2.0)));
        assert!(p[0].parse_value("99").is_err() && p[0].parse_value("NaN").is_err());
        assert_eq!(p[1].parse_value("#ABCDEF"), Ok(ParamValue::Text("#abcdef".into())));
        assert_eq!(p[2].parse_value("off"), Ok(ParamValue::Bool(false)));
        assert_eq!(p[3].parse_value("windy"), Ok(ParamValue::Text("Windy".into())));
        assert_eq!(p[3].parse_value("2"), Ok(ParamValue::Text("Storm".into())));
        assert!(p[3].parse_value("5").is_err());
        assert!(p[3].accepts(&ParamValue::Int(2)) && !p[3].accepts(&ParamValue::Int(-1)));
        assert!(!p[0].accepts(&ParamValue::Bool(true)));
    }

    #[test]
    fn packing_matches_the_declared_block() {
        let p = params();
        let mut v = Values::new();
        v.insert("speed".into(), ParamValue::Float(2.0));
        let b = pack(&p, &v);
        assert_eq!(b.len(), 32);
        let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((f(0), (f(4) * 255.0).round(), f(8)), (1.0, 128.0, 0.0));
        assert_eq!(f(16), 2.0);
        assert_eq!((b[20], b[24]), (1, 1));
        let glsl = declaration(&p, ShaderLang::Glsl);
        assert!(glsl.contains("{ vec3 tint; float nouwall_pad0; float speed; int nouwall_bool_rain; int style; }"), "{glsl}");
        assert_eq!(declaration(&[], ShaderLang::Wgsl), "");
        assert_eq!(pack(&[], &v).len(), 16);
    }

    #[test]
    fn values_roundtrip_through_toml() {
        let mut v = Values::new();
        v.insert("speed".into(), ParamValue::Float(2.0));
        v.insert("rain".into(), ParamValue::Bool(false));
        v.insert("tint".into(), ParamValue::Text("#010203".into()));
        let text = toml::to_string(&v).unwrap();
        assert_eq!(toml::from_str::<Values>(&text).unwrap(), v);
    }
}
