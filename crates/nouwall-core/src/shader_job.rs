//! What goes to the process that compiles shaders, and what comes back. The
//! answer is also what the cache keeps.

use serde::{Deserialize, Serialize};

use crate::i18n::{self, Lang};
use crate::shader::Reads;
use crate::shader_source::{FullShader, ShaderError};

/// Bytecode for the graphics card, with what the shader reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compiled {
    pub code: Vec<u8>,
    pub reads: Reads,
}

pub type Answer = Result<Compiled, Vec<ShaderError>>;

#[derive(Serialize, Deserialize)]
struct Request {
    /// For the messages.
    language: Lang,
    shader: FullShader,
}

#[derive(Serialize, Deserialize)]
struct Refused {
    errors: Vec<ShaderError>,
}

const COMPILED: u8 = b'C';
const REFUSED: u8 = b'E';
/// Direct3D bytecode starts with this.
const MAGIC: &[u8] = b"DXBC";

pub fn request(shader: &FullShader) -> Vec<u8> {
    toml::to_string(&Request { language: i18n::current(), shader: shader.clone() }).unwrap_or_default().into_bytes()
}

/// The shader of a request. Messages are in its language from now on.
pub fn read_request(bytes: &[u8]) -> Option<FullShader> {
    let r: Request = toml::from_str(std::str::from_utf8(bytes).ok()?).ok()?;
    i18n::set(r.language);
    Some(r.shader)
}

pub fn to_bytes(answer: &Answer) -> Vec<u8> {
    match answer {
        Ok(c) => [&[COMPILED][..], &c.reads.to_bits().to_le_bytes(), &c.code].concat(),
        Err(errors) => {
            let text = toml::to_string(&Refused { errors: errors.clone() }).unwrap_or_default();
            [&[REFUSED][..], text.as_bytes()].concat()
        }
    }
}

/// `None` when it is not a whole answer.
pub fn from_bytes(bytes: &[u8]) -> Option<Answer> {
    match bytes {
        [COMPILED, a, b, code @ ..] if code.starts_with(MAGIC) => {
            Some(Ok(Compiled { code: code.to_vec(), reads: Reads::from_bits(u16::from_le_bytes([*a, *b])) }))
        }
        [REFUSED, text @ ..] => Some(Err(toml::from_str::<Refused>(std::str::from_utf8(text).ok()?).ok()?.errors)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_source::{assemble, ShaderLang};

    #[test]
    fn a_shader_arrives_as_it_was() {
        let source = "// \"quotes\" '''and''' \\ \t \u{1f600}\r\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(iTime); }\n";
        let shader = assemble(ShaderLang::Glsl, source, &[]);
        let back = read_request(&request(&shader)).unwrap();
        assert_eq!(back, shader);
        // Errors still have the lines of the author.
        let wrong = assemble(ShaderLang::Glsl, "\nvoid mainImage(out vec4 c, in vec2 p) { c = nope; }", &[]);
        assert_eq!(read_request(&request(&wrong)).unwrap().check().unwrap_err()[0].line, 2);
        assert_eq!(read_request(b"nonsense"), None);
    }

    #[test]
    fn answers_arrive_as_they_were() {
        let reads = Reads { time: true, mouse: true, params: true, channels: [false, true, false, true], ..Default::default() };
        let errors = vec![ShaderError { line: 3, column: 7, message: "a\n\"b\"".into() }, ShaderError::whole("c")];
        for answer in [Ok(Compiled { code: b"DXBC\0\xff".to_vec(), reads }), Err(errors), Err(Vec::new())] {
            assert_eq!(from_bytes(&to_bytes(&answer)), Some(answer));
        }
        for bytes in [&b""[..], b"C", b"C\x01\0", b"C\x01\0nonsense", b"Ewhat", b"DXBC of an older version"] {
            assert_eq!(from_bytes(bytes), None);
        }
    }

    #[test]
    fn every_input_has_its_own_bit() {
        for bit in 0..9 {
            let r = Reads::from_bits(1 << bit);
            assert_ne!(r, Reads::default());
            assert_eq!(r.to_bits(), 1 << bit);
        }
        assert_eq!(Reads::from_bits(1), Reads { time: true, ..Default::default() });
    }
}
