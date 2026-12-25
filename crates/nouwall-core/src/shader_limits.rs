//! Refuses shaders the compilers cannot digest, before they see them: too long,
//! macros that grow without end, or nested deeper than their stack allows.
//!
//! The macros are filled in like the compiler does it, but only to count. Both
//! sides of an `#if` count.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::shader_source::ShaderLang;
use crate::tr;

pub const MAX_BYTES: usize = 256 * 1024;
/// Words and signs once every macro is filled in. The time a compiler needs
/// grows faster than this number.
const MAX_TOKENS: usize = 200_000;
/// Words and signs to look at while the macros are filled in.
const MAX_STEPS: usize = 1_000_000;
/// Operators, brackets and branches inside each other. The compilers call
/// themselves for each one.
const MAX_DEPTH: usize = 1_000;

/// What is wrong, and the line in `code`; 0 when it is about the whole text.
pub(crate) type Refusal = (u32, String);

pub(crate) fn check(lang: ShaderLang, code: &str) -> Result<(), Refusal> {
    if code.len() > MAX_BYTES {
        return Err((0, too_long()));
    }
    let mut lines = Lexer::new(lang, code);
    let (mut macros, mut depth, mut text, mut count) = (Macros::default(), Depth::default(), Vec::new(), 0);
    loop {
        let line = lines.next_line();
        let is_directive = lang == ShaderLang::Glsl && line.as_ref().is_some_and(|l| l[0].text == "#");
        if let Some(l) = line.as_ref().filter(|_| !is_directive) {
            // A macro call may go over many lines.
            text.extend_from_slice(l);
            continue;
        }
        let filled = macros.fill_in(&std::mem::take(&mut text))?;
        depth.measure(&filled)?;
        if let Some(one_more) = filled.get(MAX_TOKENS - count) {
            return Err((one_more.line, too_many()));
        }
        count += filled.len();
        match line {
            Some(l) => macros.directive(&l[1..])?,
            None => return Ok(()),
        }
    }
}

pub fn too_long() -> String {
    tr!("a shader may have at most {} KB of text", "teks shader paling banyak {} KB", MAX_BYTES / 1024)
}

fn too_many() -> String {
    tr!("the shader is too long once its macros are filled in", "shader terlalu panjang setelah macro-nya diisi")
}

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: u32,
}

impl<'a> Token<'a> {
    /// Nothing is between this one and the next.
    fn touches(&self, next: &Token<'a>) -> bool {
        self.text.as_ptr() as usize + self.text.len() == next.text.as_ptr() as usize
    }
}

struct Lexer<'a> {
    lang: ShaderLang,
    rest: &'a str,
    line: u32,
}

impl<'a> Lexer<'a> {
    fn new(lang: ShaderLang, code: &'a str) -> Self {
        Self { lang, rest: code, line: 1 }
    }

    fn take(&mut self, bytes: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(bytes);
        self.rest = rest;
        self.line += taken.matches('\n').count() as u32;
        taken
    }

    /// Length of the comment that starts here. Those of WGSL can be nested.
    fn comment(&self) -> usize {
        let (mut open, mut at) = (1, 2);
        while let Some(length) = self.rest[at..].find("*/") {
            if self.lang == ShaderLang::Wgsl {
                open += self.rest[at..at + length].matches("/*").count();
            }
            (open, at) = (open - 1, at + length + 2);
            if open == 0 {
                return at;
            }
        }
        self.rest.len()
    }

    /// The words and signs up to the end of a line that has any.
    fn next_line(&mut self) -> Option<Vec<Token<'a>>> {
        let mut out = Vec::new();
        while let Some(c) = self.rest.chars().next() {
            if self.rest.starts_with("//") {
                self.take(self.rest.find('\n').unwrap_or(self.rest.len()));
            } else if self.rest.starts_with("/*") {
                self.take(self.comment());
            } else if c == '\n' && !out.is_empty() {
                break;
            } else if c == '\\' && self.rest[1..].trim_start_matches('\r').starts_with('\n') {
                // The line goes on.
                self.take(self.rest.find('\n').unwrap_or(0) + 1);
            } else if c.is_whitespace() {
                self.take(c.len_utf8());
            } else {
                let line = self.line;
                let word = self.rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(self.rest.len());
                let length = match c {
                    '0'..='9' => word,
                    _ if c.is_alphanumeric() || c == '_' => self.rest[..word].find('.').unwrap_or(word),
                    _ => sign(self.rest).unwrap_or(c.len_utf8()),
                };
                out.push(Token { text: self.take(length), line });
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

/// Length of an operator with two characters.
fn sign(text: &str) -> Option<usize> {
    const TWO: [&str; 18] = ["==", "!=", "<=", ">=", "&&", "||", "^^", "++", "--", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "->", "|="];
    TWO.iter().any(|t| text.starts_with(t)).then_some(2)
}

type Arguments<'t, 'a> = Option<(Vec<&'t [Token<'a>]>, usize)>;

struct Macro<'a> {
    /// `None` when it is used without brackets.
    params: Option<Vec<&'a str>>,
    body: Vec<Token<'a>>,
}

#[derive(Default)]
struct Macros<'a> {
    known: HashMap<&'a str, Rc<Macro<'a>>>,
    /// Being filled in: a macro does not start again inside itself.
    busy: HashSet<&'a str>,
    steps: usize,
    /// Where the text is that is being filled in.
    line: u32,
}

impl<'a> Macros<'a> {
    fn directive(&mut self, line: &[Token<'a>]) -> Result<(), Refusal> {
        match (line.first().map(|t| t.text), line.get(1)) {
            (Some("define"), Some(name)) => {
                let mut body = &line[2..];
                let mut params = None;
                if body.first().is_some_and(|t| t.text == "(" && name.touches(t)) {
                    let end = body.iter().position(|t| t.text == ")").unwrap_or(body.len() - 1);
                    params = Some(body[1..end.max(1)].iter().map(|t| t.text).filter(|t| *t != ",").collect());
                    body = &body[end + 1..];
                }
                self.known.insert(name.text, Rc::new(Macro { params, body: body.to_vec() }));
            }
            (Some("undef"), Some(name)) => drop(self.known.remove(name.text)),
            // The condition has macros and brackets too.
            (Some("if" | "elif" | "line"), _) => Depth::default().measure(&self.fill_in(&line[1..])?)?,
            _ => {}
        }
        Ok(())
    }

    fn fill_in(&mut self, text: &[Token<'a>]) -> Result<Vec<Token<'a>>, Refusal> {
        let mut out = Vec::new();
        self.expand(text, &mut out)?;
        Ok(out)
    }

    fn count(&mut self, steps: usize) -> Result<(), Refusal> {
        self.steps += steps;
        if self.steps > MAX_STEPS { Err((self.line, too_many())) } else { Ok(()) }
    }

    fn expand(&mut self, text: &[Token<'a>], out: &mut Vec<Token<'a>>) -> Result<(), Refusal> {
        let mut at = 0;
        while let Some(&t) = text.get(at) {
            at += 1;
            if self.busy.is_empty() {
                self.line = t.line;
            }
            self.count(1)?;
            // An error is about the line that uses a macro.
            let same = Token { line: self.line, ..t };
            let Some(m) = self.known.get(t.text).filter(|_| !self.busy.contains(t.text)).cloned() else {
                out.push(same);
                continue;
            };
            let mut body = Cow::Borrowed(&m.body[..]);
            if let Some(params) = &m.params {
                let Some((given, length)) = self.arguments(&text[at..])? else {
                    out.push(same);
                    continue;
                };
                at += length;
                body = Cow::Owned(self.insert(&m.body, params, given)?);
            }
            self.busy.insert(t.text);
            self.expand(&body, out)?;
            self.busy.remove(t.text);
        }
        Ok(())
    }

    /// What is between the brackets, split at the commas, and its length.
    fn arguments<'t>(&mut self, text: &'t [Token<'a>]) -> Result<Arguments<'t, 'a>, Refusal> {
        if text.first().is_none_or(|t| t.text != "(") {
            return Ok(None);
        }
        let (mut out, mut open, mut from) = (Vec::new(), 0, 1);
        for (i, t) in text.iter().enumerate() {
            self.count(1)?;
            match t.text {
                "(" => open += 1,
                "," if open == 1 => {
                    out.push(&text[from..i]);
                    from = i + 1;
                }
                ")" if open == 1 => {
                    out.push(&text[from..i]);
                    return Ok(Some((out, i + 1)));
                }
                ")" => open -= 1,
                _ => {}
            }
        }
        Ok(None)
    }

    /// The body of a macro with what was given for its parameters.
    fn insert(&mut self, body: &[Token<'a>], params: &[&str], given: Vec<&[Token<'a>]>) -> Result<Vec<Token<'a>>, Refusal> {
        let filled = given.into_iter().map(|g| self.fill_in(g)).collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for t in body {
            match params.iter().position(|p| *p == t.text).and_then(|i| filled.get(i)) {
                Some(text) => {
                    self.count(text.len())?;
                    out.extend_from_slice(text);
                }
                None => out.push(*t),
            }
        }
        Ok(out)
    }
}

/// How deep the parts of a shader are inside each other, at most.
#[derive(Default)]
struct Depth {
    outer: Vec<Level>,
    here: Level,
    total: usize,
}

/// Inside one pair of brackets.
#[derive(Default, Clone, Copy)]
struct Level {
    /// Since the last comma or statement: each operator can hold all before it.
    nested: usize,
    /// The statement before; an `else` goes on inside it.
    before: usize,
}

impl Depth {
    fn set(&mut self, nested: usize) {
        self.total = self.total - self.here.nested + nested;
        self.here.nested = nested;
    }

    fn end_statement(&mut self) {
        self.here.before = self.here.nested;
        self.set(0);
    }

    fn measure(&mut self, text: &[Token]) -> Result<(), Refusal> {
        for t in text {
            match t.text {
                "(" | "[" | "{" => {
                    self.set(self.here.nested + 1);
                    self.outer.push(std::mem::take(&mut self.here));
                }
                ")" | "]" | "}" => {
                    self.set(0);
                    self.here = self.outer.pop().unwrap_or_default();
                    if t.text == "}" {
                        self.end_statement();
                    }
                }
                "," => self.set(0),
                ";" => self.end_statement(),
                "else" => self.set(self.here.before + 1),
                "do" => self.set(self.here.nested + 1),
                word if word.starts_with(|c: char| c.is_alphanumeric() || c == '_') => {}
                _ => self.set(self.here.nested + 1),
            }
            if self.total > MAX_DEPTH {
                let text = tr!("too many operators or brackets inside each other", "terlalu banyak operator atau kurung yang bersarang");
                return Err((t.line, text));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glsl(code: &str) -> Result<(), u32> {
        check(ShaderLang::Glsl, code).map_err(|(line, _)| line)
    }

    /// `count` macros that each use the one before twice.
    fn doubling(count: usize, one: impl Fn(usize) -> String) -> String {
        (1..=count).map(|i| one(i) + "\n").collect()
    }

    #[test]
    fn macros_that_double_are_refused_at_the_line_that_uses_them() {
        let macros = |n| "#define A0 x\n".to_string() + &doubling(n, |i| format!("#define A{i} A{0} + A{0}", i - 1));
        assert_eq!(glsl(&(macros(8) + "float f(float x) { return A8; }")), Ok(()));
        for n in [16, 24, 60] {
            let code = macros(n) + &format!("\nfloat f(float x) {{\n return A{n}; }}");
            assert_eq!(glsl(&code), Err(n as u32 + 4), "{n}");
        }
        // Flat text is not deep, only long.
        let statements = "#define S0 x+=1.;\n".to_string() + &doubling(24, |i| format!("#define S{i} S{0} S{0}", i - 1));
        assert_eq!(glsl(&(statements.clone() + "S6")), Ok(()));
        assert_eq!(glsl(&(statements + "S24")), Err(26));
    }

    #[test]
    fn macros_with_parameters_are_counted_too() {
        let chain = "#define F0(x) x;x\n".to_string() + &doubling(24, |i| format!("#define F{i}(x) F{0}(x);F{0}(x)", i - 1));
        assert_eq!(glsl(&(chain + "F24(y)")), Err(26));
        let inside = |n: usize| format!("#define D(x) x;x\n{}y{}", "D(".repeat(n), ")".repeat(n));
        assert_eq!(glsl(&inside(8)), Ok(()));
        assert_eq!(glsl(&inside(30)), Err(2));
        // Handed over by name, and never closed.
        assert_eq!(glsl(&format!("#define D(x) x;x\n#define T(f,x) f(f(f(f(f(f(x))))))\n{}y{}", "T(D,".repeat(5), ")".repeat(5))), Err(3));
        assert_eq!(glsl(&("#define D(x) x\n".to_string() + &"D(".repeat(100_000))), Err(2));
        // A condition is worked out before the text.
        let macros = "#define A0 1\n".to_string() + &doubling(24, |i| format!("#define A{i} A{0}+A{0}", i - 1));
        assert_eq!(glsl(&(macros + "#if A24\n#endif")), Err(26));
    }

    #[test]
    fn macros_that_name_themselves_end() {
        assert_eq!(glsl("#define a b a\n#define b a b\n#define c(x) c(x) x\na b c(a) c(c(1)) c"), Ok(()));
        assert_eq!(glsl("#define\n#define q(\n#define r(a\n#undef\n#undef q\nq( r(1) # define x"), Ok(()));
    }

    #[test]
    fn brackets_and_operators_can_be_too_deep() {
        for (open, close) in [("(", ")"), ("sin(", ")"), ("{", "}"), ("x ? y : ", ""), ("- ", ""), ("x + ", ""), ("if (x) ", ""), ("if (x) y; else ", ""), ("if (x) { y; } else ", ""), ("do ", ""), ("a[", "]")] {
            let code = |n: usize| format!("\n{}x{};", open.repeat(n), close.repeat(n));
            assert_eq!(glsl(&code(100)), Ok(()), "{open}");
            assert_eq!(glsl(&code(1_200)), Err(2), "{open}");
        }
        assert_eq!(glsl(&format!("#if {}1{}\n#endif", "(".repeat(5_000), ")".repeat(5_000))), Err(1));
        assert_eq!(check(ShaderLang::Wgsl, &format!("let a = b{};", " + b".repeat(5_000))).map_err(|e| e.0), Err(1));
    }

    #[test]
    fn long_lists_are_not_deep() {
        let table = format!("const vec2 t[] = vec2[]({}vec2(1.0, -2.5e-3));", "vec2(1.0, -2.5e-3), ".repeat(4_000));
        assert_eq!(glsl(&table), Ok(()));
        assert_eq!(glsl(&"x += 1.0; { y = -x; } if (x > 1.0) { y = x; } else { y = 2.0; }\n".repeat(2_000)), Ok(()));
    }

    #[test]
    fn comments_do_not_count() {
        let deep = "(".repeat(5_000);
        assert_eq!(glsl(&format!("// {deep}\n/* {deep}\n{deep} */ float a; // {deep}")), Ok(()));
        assert_eq!(check(ShaderLang::Wgsl, &format!("/* a /* b */ {deep} */ x")), Ok(()));
        assert_eq!(glsl(&format!("/* a /* b */\n{deep}")), Err(2));
        assert_eq!(glsl("/* never closed"), Ok(()));
    }

    #[test]
    fn a_macro_goes_on_over_a_backslash() {
        let code = "#define A0 x; \\\n x;\n".to_string() + &doubling(24, |i| format!("#define A{i} A{0} \\\r\n A{0}", i - 1)) + "A24";
        assert_eq!(glsl(&code), Err(51));
    }

    #[test]
    fn text_has_a_limit() {
        assert_eq!(glsl(&" ".repeat(MAX_BYTES)), Ok(()));
        assert_eq!(glsl(&" ".repeat(MAX_BYTES + 1)), Err(0));
        assert_eq!(glsl(&"\u{e9}\u{4e2d}".repeat(1_000)), Ok(()));
    }
}
