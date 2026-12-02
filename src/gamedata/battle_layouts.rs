//! Battle-result field layouts computed from the game's own scripts (no learning needed).
//!
//! The game packs battle results as positional lists whose first entry is a checksum of the layout
//! (`DictPacker.checksum`: CRC32 of every field's name, type, default, packer type and aggregator,
//! formatted with Python 2's `str()`). The layouts themselves are defined in
//! `scripts/common/battle_results/*.pyc` inside `res/packages/scripts.pkg` as module-level lists of
//! `(name, type, default, packer, aggregator, entryType)` tuples. This module reads those Python 2.7
//! bytecode files (marshal format), evaluates their module-level code symbolically (just enough
//! opcodes to build the lists), and recomputes every layout and its checksum the way the game does:
//! per game mode (the shared list plus the mode's own module, with and without the battle pass
//! fields) and per entry type. Nothing is copied from the game: everything is read at runtime.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pkg::Pkg;

/// Bumped when the computation changes, so cached files from older builds are recomputed.
const FORMAT: u32 = 1;

/// One packed list layout.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Layout {
    /// `COMMON`, `PLAYER_INFO`, `VEHICLE_ALL`, `VEHICLE_SELF`, `ACCOUNT_ALL`, `ACCOUNT_SELF`.
    pub entry: String,
    /// The game mode module it was first built for (`default`, `random`, ...; `+bp` = with battle pass).
    pub mode: String,
    /// Field names; position `i` of a packed list (after the checksum at 0) is `names[i - 1]`.
    pub names: Vec<String>,
    /// What an empty (None) entry stands for, per field (None = not representable as JSON).
    pub defaults: Vec<Option<Value>>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Layouts {
    #[serde(default)]
    pub format: u32,
    /// checksum (signed, as in the packed lists) -> layout
    pub layouts: BTreeMap<i32, Layout>,
    /// Layouts whose checksum could not be computed (e.g. a non-empty dict default).
    #[serde(default)]
    pub errors: Vec<String>,
}

impl Layouts {
    pub fn get(&self, checksum: i64) -> Option<&Layout> {
        i32::try_from(checksum).ok().and_then(|c| self.layouts.get(&c))
    }
}

// ------------------------------------------------------------------------------------------------
// Python 2.7 marshal

#[derive(Debug)]
pub struct Code {
    code: Vec<u8>,
    consts: Vec<Obj>,
    names: Vec<String>,
    name: String,
}

/// A Python value, or a symbolic stand-in for something we don't evaluate.
#[derive(Debug, Clone)]
enum Obj {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Python 2 `str`
    Bytes(Vec<u8>),
    /// Python 2 `unicode`
    Unicode(String),
    Tuple(Vec<Obj>),
    List(Vec<Obj>),
    Set,
    Dict(Vec<(Obj, Obj)>),
    Code(Rc<Code>),
    /// Unresolved expression, e.g. `BATTLE_RESULT_ENTRY_TYPE.VEHICLE_ALL` or `DictPacker(...)`.
    Sym(String),
    /// Attribute namespace (a class body or an enum-like table we supply).
    Ns(Rc<HashMap<String, Obj>>),
    Other,
}

fn sym(s: impl Into<String>) -> Obj {
    Obj::Sym(s.into())
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
    refs: Vec<Obj>,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn raw(&mut self, n: usize) -> Option<&[u8]> {
        let v = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(v)
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.raw(4)?.try_into().ok()?))
    }
    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.i32()?).ok()
    }
    fn items(&mut self) -> Option<Vec<Obj>> {
        let n = self.len()?;
        (0..n).map(|_| self.obj()).collect()
    }
    fn string(&mut self) -> Option<String> {
        match self.obj()? {
            Obj::Bytes(b) => Some(String::from_utf8_lossy(&b).into_owned()),
            Obj::Unicode(s) => Some(s),
            _ => None,
        }
    }
    fn obj(&mut self) -> Option<Obj> {
        let t = self.u8()?;
        Some(match t {
            b'0' | b'N' => Obj::None,
            b'F' => Obj::Bool(false),
            b'T' => Obj::Bool(true),
            b'S' | b'.' => Obj::Other,
            b'i' => Obj::Int(self.i32()? as i64),
            b'I' => Obj::Int(i64::from_le_bytes(self.raw(8)?.try_into().ok()?)),
            b'l' => {
                let n = self.i32()?;
                let mut v: i128 = 0;
                let mut ok = true;
                for k in 0..n.unsigned_abs() {
                    let d = u16::from_le_bytes(self.raw(2)?.try_into().ok()?) as i128;
                    if k >= 8 {
                        ok = false;
                    } else {
                        v |= d << (15 * k);
                    }
                }
                let v = if n < 0 { -v } else { v };
                match i64::try_from(v) {
                    Ok(v) if ok => Obj::Int(v),
                    _ => Obj::Other,
                }
            }
            b'f' => {
                let n = self.u8()? as usize;
                Obj::Float(std::str::from_utf8(self.raw(n)?).ok()?.trim().parse().ok()?)
            }
            b'g' => Obj::Float(f64::from_le_bytes(self.raw(8)?.try_into().ok()?)),
            b's' | b't' => {
                let n = self.len()?;
                let s = Obj::Bytes(self.raw(n)?.to_vec());
                if t == b't' {
                    self.refs.push(s.clone());
                }
                s
            }
            b'R' => {
                let i = self.len()?;
                self.refs.get(i)?.clone()
            }
            b'u' => {
                let n = self.len()?;
                Obj::Unicode(String::from_utf8_lossy(self.raw(n)?).into_owned())
            }
            b'(' => Obj::Tuple(self.items()?),
            b'[' => Obj::List(self.items()?),
            b'<' | b'>' => {
                self.items()?;
                Obj::Set
            }
            b'{' => {
                let mut d = Vec::new();
                loop {
                    if *self.b.get(self.p)? == b'0' {
                        self.p += 1;
                        break;
                    }
                    let k = self.obj()?;
                    let v = self.obj()?;
                    d.push((k, v));
                }
                Obj::Dict(d)
            }
            b'c' => {
                for _ in 0..4 {
                    self.i32()?; // argcount, nlocals, stacksize, flags
                }
                let code = match self.obj()? {
                    Obj::Bytes(b) => b,
                    _ => return None,
                };
                let consts = match self.obj()? {
                    Obj::Tuple(t) => t,
                    _ => return None,
                };
                let names = match self.obj()? {
                    Obj::Tuple(t) => t
                        .into_iter()
                        .map(|n| match n {
                            Obj::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                            Obj::Unicode(s) => s,
                            _ => String::new(),
                        })
                        .collect(),
                    _ => return None,
                };
                for _ in 0..4 {
                    self.obj()?; // varnames, freevars, cellvars, filename
                }
                let name = self.string()?;
                self.i32()?; // firstlineno
                self.obj()?; // lnotab
                Obj::Code(Rc::new(Code { code, consts, names, name }))
            }
            _ => return None,
        })
    }
}

/// The module code object of a Python 2.7 `.pyc`.
pub fn load_pyc(data: &[u8]) -> Option<Rc<Code>> {
    if data.get(..4)? != b"\x03\xf3\r\n" {
        return None;
    }
    match (Reader { b: data.get(8..)?, p: 0, refs: Vec::new() }).obj()? {
        Obj::Code(c) => Some(c),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------
// Symbolic evaluation of module-level bytecode

/// Rough Python repr, only used to build symbolic names (only their shape before `(` matters).
fn repr(o: &Obj) -> String {
    match o {
        Obj::None => "None".into(),
        Obj::Bool(b) => if *b { "True" } else { "False" }.into(),
        Obj::Int(i) => i.to_string(),
        Obj::Float(f) => float_repr(*f),
        Obj::Bytes(b) => format!("b{}", str_repr(&latin1(b))),
        Obj::Unicode(s) => str_repr(s),
        Obj::Tuple(t) => format!("({})", t.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Obj::List(t) => format!("[{}]", t.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Obj::Sym(s) => s.clone(),
        _ => "<obj>".into(),
    }
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Evaluate a module (or class body); returns what it stores under each name.
fn module_names(code: &Code, env: &HashMap<String, Obj>) -> HashMap<String, Obj> {
    let mut env = env.clone();
    let mut out = HashMap::new();
    let mut stack: Vec<Obj> = Vec::new();
    let b = &code.code;
    let (mut i, mut ext) = (0usize, 0usize);
    let name = |a: usize| code.names.get(a).cloned().unwrap_or_default();
    while i < b.len() {
        let op = b[i];
        let arg = if op >= 90 {
            let a = (*b.get(i + 1).unwrap_or(&0) as usize) | ((*b.get(i + 2).unwrap_or(&0) as usize) << 8) | ext;
            i += 3;
            ext = 0;
            a
        } else {
            i += 1;
            0
        };
        let take = |stack: &mut Vec<Obj>, n: usize| stack.split_off(stack.len().saturating_sub(n));
        match op {
            145 => ext = arg << 16, // EXTENDED_ARG
            100 => stack.push(code.consts.get(arg).cloned().unwrap_or(Obj::Other)), // LOAD_CONST
            101 => {
                // LOAD_NAME
                let n = name(arg);
                stack.push(match n.as_str() {
                    "True" => Obj::Bool(true),
                    "False" => Obj::Bool(false),
                    "None" => Obj::None,
                    _ => env.get(&n).cloned().unwrap_or_else(|| sym(n)),
                });
            }
            106 => {
                // LOAD_ATTR
                let o = stack.pop().unwrap_or(Obj::Other);
                let n = name(arg);
                stack.push(match &o {
                    Obj::Ns(d) => d.get(&n).cloned().unwrap_or_else(|| sym("?")),
                    Obj::Dict(_) => sym("?"),
                    o => sym(format!("{}.{n}", repr(o))),
                });
            }
            102 => {
                // BUILD_TUPLE
                let v = take(&mut stack, arg);
                stack.push(Obj::Tuple(v));
            }
            103 => {
                // BUILD_LIST
                let v = take(&mut stack, arg);
                stack.push(Obj::List(v));
            }
            90 => {
                // STORE_NAME
                let v = stack.pop().unwrap_or(Obj::None);
                let n = name(arg);
                out.insert(n.clone(), v.clone());
                env.insert(n, v);
            }
            131 => {
                // CALL_FUNCTION
                let (na, nk) = (arg & 0xff, (arg >> 8) & 0xff);
                let args = take(&mut stack, na + 2 * nk);
                let f = stack.pop().unwrap_or(Obj::Other);
                stack.push(match (&f, args.first()) {
                    (Obj::Sym(s), Some(Obj::Tuple(a) | Obj::List(a))) if s == "len" => Obj::Int(a.len() as i64),
                    (Obj::Sym(s), Some(Obj::Int(v))) if s == "int" => Obj::Int(*v),
                    (Obj::Sym(s), Some(Obj::Bool(v))) if s == "int" => Obj::Int(*v as i64),
                    _ => sym(format!("{}({})", repr(&f), args.iter().map(repr).collect::<Vec<_>>().join(", "))),
                });
            }
            20 => {
                // BINARY_MULTIPLY
                let r = stack.pop().unwrap_or(Obj::Other);
                let l = stack.pop().unwrap_or(Obj::Other);
                stack.push(match (&l, &r) {
                    (Obj::List(v), Obj::Int(n)) => Obj::List((0..(*n).max(0)).flat_map(|_| v.iter().cloned()).collect()),
                    _ => sym(format!("{}*{}", repr(&l), repr(&r))),
                });
            }
            23 => {
                // BINARY_ADD
                let r = stack.pop().unwrap_or(Obj::Other);
                let l = stack.pop().unwrap_or(Obj::Other);
                stack.push(match (l, r) {
                    (Obj::List(mut a), Obj::List(b)) => {
                        a.extend(b);
                        Obj::List(a)
                    }
                    (l, r) => sym(format!("{}+{}", repr(&l), repr(&r))),
                });
            }
            105 => stack.push(Obj::Dict(Vec::new())), // BUILD_MAP
            54 => {
                // STORE_MAP
                let k = stack.pop().unwrap_or(Obj::Other);
                let v = stack.pop().unwrap_or(Obj::Other);
                if let Some(Obj::Dict(d)) = stack.last_mut() {
                    d.push((k, v));
                }
            }
            1 => {
                stack.pop(); // POP_TOP
            }
            108 => {
                // IMPORT_NAME
                stack.pop();
                stack.pop();
                stack.push(sym("module"));
            }
            109 => {
                // IMPORT_FROM
                let n = name(arg);
                stack.push(env.get(&n).cloned().unwrap_or_else(|| sym(n)));
            }
            _ => stack.push(sym(format!("op{op}"))), // anything else: an opaque value
        }
    }
    out
}

/// The attributes of a simple class body (e.g. `FLAG_ACTION` in `constants.pyc`).
fn class_attrs(module: &Code, cls: &str) -> HashMap<String, Obj> {
    for c in &module.consts {
        if let Obj::Code(c) = c {
            if c.name == cls {
                return module_names(c, &HashMap::new());
            }
        }
    }
    HashMap::new()
}

// ------------------------------------------------------------------------------------------------
// Python 2 str() and the checksum

const PYTYPES: [&str; 10] = ["int", "float", "str", "bool", "list", "tuple", "dict", "set", "long", "unicode"];

/// Python's repr() of a float (shortest round-trip digits; exponent form below 1e-4 and from 1e16).
fn float_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf" } else { "-inf" }.into();
    }
    let e = format!("{v:e}"); // shortest digits, e.g. "1.5e-5"
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let s = if exp >= 0 {
            let int_len = exp as usize + 1;
            let (a, b) = if digits.len() > int_len { digits.split_at(int_len) } else { (digits.as_str(), "") };
            let a = format!("{a:0<int_len$}");
            format!("{a}.{}", if b.is_empty() { "0" } else { b })
        } else {
            format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
        };
        format!("{sign}{s}")
    } else {
        let m = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        format!("{sign}{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

/// C's `%.12g` (Python 2's str() of a float with a fractional part).
fn format_g12(v: f64) -> String {
    let e = format!("{v:.11e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if !(-4..12).contains(&exp) {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        strip(&format!("{:.*}", (11 - exp) as usize, v))
    }
}

/// Python's repr() of a str (the quoting it picks).
fn str_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut o = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

fn py2_repr(v: &Obj) -> Option<String> {
    Some(match v {
        Obj::None => "None".into(),
        Obj::Bool(b) => if *b { "True" } else { "False" }.into(),
        Obj::Bytes(b) => str_repr(&latin1(b)),
        Obj::Int(i) => i.to_string(),
        Obj::Float(f) => float_repr(*f),
        Obj::Tuple(t) => {
            let items = t.iter().map(py2_repr).collect::<Option<Vec<_>>>()?;
            format!("({}{}", items.join(", "), if items.len() == 1 { ",)" } else { ")" })
        }
        Obj::List(t) => format!("[{}]", t.iter().map(py2_repr).collect::<Option<Vec<_>>>()?.join(", ")),
        // A non-empty dict's order depends on Python 2's hashing: not reproduced.
        Obj::Dict(d) if d.is_empty() => "{}".into(),
        _ => return None,
    })
}

/// Python 2's str() of a field's type or default.
fn py2_str(v: &Obj) -> Option<String> {
    match v {
        Obj::Bytes(b) => Some(latin1(b)),
        Obj::Float(f) if !f.is_finite() => None,
        Obj::Float(f) if *f != f.trunc() => Some(format_g12(*f)),
        Obj::Sym(s) if s == "set()" => Some("set([])".into()),
        Obj::Sym(s) if PYTYPES.contains(&s.as_str()) => Some(format!("<type '{s}'>")),
        Obj::Sym(s) if s.ends_with(".selectedBadgesEmpty()") => Some("([], [])".into()),
        v => py2_repr(v),
    }
}

/// str(type(packer)): packers are classes from DictPackers; `ValueReplayPacker` is an old-style class.
fn packer_type(p: &Obj) -> Option<String> {
    match p {
        Obj::None => Some("<type 'NoneType'>".into()),
        Obj::Sym(s) => {
            let cls = s.split('(').next().unwrap_or_default();
            Some(if cls == "ValueReplayPacker" { "<type 'instance'>".into() } else { format!("<class 'DictPackers.{cls}'>") })
        }
        _ => None,
    }
}

fn text(o: &Obj) -> Option<String> {
    match o {
        Obj::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        Obj::Unicode(s) => Some(s.clone()),
        _ => None,
    }
}

/// `(name, type, default, packer, aggregator)` of one field.
type Field = (Obj, Obj, Obj, Obj, Obj);

/// `DictPacker.checksum`: signed CRC32 of the fields' Python 2 descriptions.
fn checksum(fields: &[Field]) -> Option<i32> {
    let mut desc = String::new();
    for (n, t, d, p, a) in fields {
        desc += &text(n)?;
        desc += &py2_str(t)?;
        desc += &py2_str(d)?;
        desc += &packer_type(p)?;
        desc += &text(a)?;
    }
    let bytes = desc.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<Vec<u8>>>()?;
    let mut crc = flate2::Crc::new();
    crc.update(&bytes);
    Some(crc.sum() as i32)
}

/// The value an empty entry unpacks to, as JSON (the replay's results block shape).
fn default_json(d: &Obj) -> Option<Value> {
    Some(match d {
        Obj::None => Value::Null,
        Obj::Bool(b) => Value::Bool(*b),
        Obj::Int(i) => Value::from(*i),
        Obj::Float(f) => serde_json::Number::from_f64(*f).map(Value::Number)?,
        Obj::Bytes(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        Obj::Unicode(s) => Value::String(s.clone()),
        Obj::Tuple(t) | Obj::List(t) => Value::Array(t.iter().map(default_json).collect::<Option<_>>()?),
        Obj::Dict(d) if d.is_empty() => Value::Object(Default::default()),
        Obj::Sym(s) if s == "set()" => Value::Array(Vec::new()),
        Obj::Sym(s) if s.ends_with(".selectedBadgesEmpty()") => Value::Array(vec![Value::Array(Vec::new()), Value::Array(Vec::new())]),
        _ => return None,
    })
}

// ------------------------------------------------------------------------------------------------
// Layouts

const ENTRY: [(&str, i64); 7] =
    [("COMMON", 1), ("ACCOUNT_SELF", 2), ("ACCOUNT_ALL", 3), ("VEHICLE_SELF", 4), ("VEHICLE_ALL", 5), ("PLAYER_INFO", 6), ("SERVER", 7)];

fn entry_name(et: i64) -> &'static str {
    ENTRY.iter().find(|e| e.1 == et).map(|e| e.0).unwrap_or("?")
}

fn entry_type(o: &Obj) -> Option<i64> {
    match o {
        Obj::Int(i) => Some(*i),
        Obj::Sym(s) => {
            let last = s.rsplit('.').next()?;
            ENTRY.iter().find(|e| e.0 == last).map(|e| e.1)
        }
        _ => None,
    }
}

fn list_of(o: Option<&Obj>) -> Vec<Obj> {
    match o {
        Some(Obj::List(l)) => l.clone(),
        _ => Vec::new(),
    }
}

const DIR: &str = "scripts/common/battle_results/";

/// Compute every layout from an opened `scripts.pkg`.
pub fn compute(pkg: &Pkg) -> Option<Layouts> {
    let rd = |n: &str| pkg.read(&format!("scripts/common/{n}.pyc")).and_then(|b| load_pyc(&b));
    let constants = rd("constants")?;
    let mut env: HashMap<String, Obj> = HashMap::new();
    env.insert("ENTRY_TYPE".into(), Obj::Ns(Rc::new(ENTRY.iter().map(|(k, v)| (k.to_string(), Obj::Int(*v))).collect())));
    for cls in ["FLAG_ACTION", "PlayerSatisfactionRating"] {
        env.insert(cls.into(), Obj::Ns(Rc::new(class_attrs(&constants, cls))));
    }
    let common = module_names(&*rd("battle_results/battle_results_common")?, &env);
    let base = list_of(common.get("BATTLE_RESULTS"));
    if base.is_empty() {
        return None;
    }
    let bp = list_of(common.get("BATTLE_PASS_RESULTS"));
    let mut modes: Vec<String> = pkg
        .names()
        .filter(|n| n.starts_with(DIR) && n.ends_with(".pyc") && !n.contains("__init__") && !n.contains("battle_results_"))
        .map(|n| n[DIR.len()..n.len() - 4].to_string())
        .collect();
    modes.sort();
    let mut all = vec![("default".to_string(), Vec::new())];
    for m in modes {
        let extra = rd(&format!("battle_results/{m}")).map(|c| list_of(module_names(&c, &env).get("BATTLE_RESULTS"))).unwrap_or_default();
        all.push((m, extra));
    }
    let mut out = Layouts { format: FORMAT, ..Default::default() };
    for (mode, extra) in &all {
        for with_bp in [false, true] {
            // entry type -> fields, in order of first appearance
            let mut per: Vec<(i64, Vec<Field>)> = Vec::new();
            let mut push = |et: i64, f: &Field| match per.iter_mut().find(|p| p.0 == et) {
                Some(p) => p.1.push(f.clone()),
                None => per.push((et, vec![f.clone()])),
            };
            let bp_part: &[Obj] = if with_bp { &bp } else { &[] };
            for e in base.iter().chain(extra).chain(bp_part) {
                let Obj::Tuple(t) = e else { continue };
                let [n, ty, d, p, a, et] = t.as_slice() else { continue };
                let Some(et) = entry_type(et) else { continue };
                if et == 7 {
                    continue; // SERVER: never sent to the client
                }
                let f: Field = (n.clone(), ty.clone(), d.clone(), p.clone(), a.clone());
                push(et, &f);
                if et == 3 {
                    push(2, &f); // ACCOUNT_ALL is also part of ACCOUNT_SELF
                }
                if et == 5 {
                    push(4, &f); // VEHICLE_ALL is also part of VEHICLE_SELF
                }
            }
            let label = format!("{mode}{}", if with_bp { "+bp" } else { "" });
            for (et, fields) in per {
                match checksum(&fields) {
                    Some(c) => {
                        out.layouts.entry(c).or_insert_with(|| Layout {
                            entry: entry_name(et).into(),
                            mode: label.clone(),
                            names: fields.iter().map(|f| text(&f.0).unwrap_or_default()).collect(),
                            defaults: fields.iter().map(|f| default_json(&f.2)).collect(),
                        });
                    }
                    None => {
                        let e = format!("{} {label}", entry_name(et));
                        if !out.errors.contains(&e) {
                            out.errors.push(e);
                        }
                    }
                }
            }
        }
    }
    Some(out)
}

/// Compute the layouts of the game installed at `root`.
pub fn compute_for_game(root: &Path) -> Option<Layouts> {
    compute(&Pkg::open(&root.join("res").join("packages").join("scripts.pkg")).ok()?)
}

/// The layouts of the game installed at `root`, computed once per game version (cached in the
/// settings folder as `battle-layouts-<version>.json`) and kept in memory.
#[cfg(not(target_arch = "wasm32"))]
pub fn for_game(root: &Path) -> Option<std::sync::Arc<Layouts>> {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    type Cached = (std::path::PathBuf, String, Instant, Option<Arc<Layouts>>);
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((r, _, at, l)) = cache.as_ref() {
        if r == root && at.elapsed() < Duration::from_secs(60) {
            return l.clone();
        }
    }
    let version = super::GameData::new(root.to_path_buf()).client_version();
    if let Some((r, v, at, l)) = cache.as_mut() {
        if r == root && *v == version {
            *at = Instant::now();
            return l.clone();
        }
    }
    let tag: String = version
        .trim_start_matches("World\u{a0}of\u{a0}Tanks ")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let file = crate::dirs::config_dir().map(|d| d.join(format!("battle-layouts-{tag}.json")));
    let saved = file
        .as_ref()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Layouts>(&b).ok())
        .filter(|l| l.format == FORMAT && !l.layouts.is_empty());
    let layouts = saved.or_else(|| {
        let l = compute_for_game(root)?;
        if let (Some(f), Ok(b)) = (&file, serde_json::to_vec(&l)) {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, b);
        }
        Some(l)
    });
    let layouts = layouts.map(Arc::new);
    *cache = Some((root.to_path_buf(), version, Instant::now(), layouts.clone()));
    layouts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Obj {
        Obj::Bytes(s.as_bytes().to_vec())
    }

    fn crc(s: &str) -> i32 {
        let mut c = flate2::Crc::new();
        c.update(s.as_bytes());
        c.sum() as i32
    }

    #[test]
    fn python2_str_formatting() {
        assert_eq!(py2_str(&Obj::Float(0.0)).unwrap(), "0.0");
        assert_eq!(py2_str(&Obj::Float(2.0)).unwrap(), "2.0");
        assert_eq!(py2_str(&Obj::Float(0.1)).unwrap(), "0.1");
        assert_eq!(py2_str(&Obj::Float(1.0 / 3.0)).unwrap(), "0.333333333333");
        assert_eq!(py2_str(&Obj::Float(1e-5)).unwrap(), "1e-05");
        assert_eq!(float_repr(1e16), "1e+16");
        assert_eq!(float_repr(123456.0), "123456.0");
        assert_eq!(float_repr(-0.00015), "-0.00015");
        assert_eq!(py2_str(&Obj::Tuple(vec![Obj::Int(0), Obj::Int(0)])).unwrap(), "(0, 0)");
        assert_eq!(py2_str(&Obj::Tuple(vec![Obj::Int(-1)])).unwrap(), "(-1,)");
        assert_eq!(py2_str(&Obj::Tuple(vec![Obj::Int(0), Obj::Float(0.0)])).unwrap(), "(0, 0.0)");
        assert_eq!(py2_str(&Obj::List(vec![b("a")])).unwrap(), "['a']");
        assert_eq!(py2_str(&b("")).unwrap(), "");
        assert_eq!(py2_str(&Obj::Dict(vec![])).unwrap(), "{}");
        assert!(py2_str(&Obj::Dict(vec![(b("k"), Obj::Int(1))])).is_none());
        assert_eq!(py2_str(&sym("set()")).unwrap(), "set([])");
        assert_eq!(py2_str(&sym("int")).unwrap(), "<type 'int'>");
        assert_eq!(py2_str(&sym("BadgesCommon.selectedBadgesEmpty()")).unwrap(), "([], [])");
        assert_eq!(py2_str(&Obj::None).unwrap(), "None");
        assert_eq!(py2_str(&Obj::Bool(false)).unwrap(), "False");
        assert_eq!(packer_type(&Obj::None).unwrap(), "<type 'NoneType'>");
        assert_eq!(packer_type(&sym("ValueReplayPacker()")).unwrap(), "<type 'instance'>");
        assert_eq!(packer_type(&sym("DeltaPacker(roundToInt)")).unwrap(), "<class 'DictPackers.DeltaPacker'>");
    }

    #[test]
    fn checksum_of_a_small_layout() {
        let fields: Vec<Field> = vec![
            (b("health"), sym("int"), Obj::Int(0), Obj::None, b("skip")),
            (b("stunDuration"), sym("float"), Obj::Float(0.0), Obj::None, b("sum")),
            (b("rank"), sym("tuple"), Obj::Tuple(vec![Obj::Int(0), Obj::Int(0)]), Obj::None, b("skip")),
            (b("events"), sym("set"), sym("set()"), Obj::None, b("skip")),
            (b("xpReplay"), sym("str"), b(""), sym("ValueReplayPacker()"), b("skip")),
        ];
        let desc = "health<type 'int'>0<type 'NoneType'>skip\
                    stunDuration<type 'float'>0.0<type 'NoneType'>sum\
                    rank<type 'tuple'>(0, 0)<type 'NoneType'>skip\
                    events<type 'set'>set([])<type 'NoneType'>skip\
                    xpReplay<type 'str'><type 'instance'>skip";
        assert_eq!(checksum(&fields), Some(crc(desc)));
        // Known value: Python 2 zlib.crc32("a") == -390611389.
        assert_eq!(crc("a"), -390611389);
    }

    /// Needs the game at D:\Games\World_of_Tanks_EU. `R9_LAYOUTS_JSON` = the prototype's
    /// layouts.json compares every name list too.
    #[test]
    #[ignore]
    fn layouts_from_installed_game() {
        let root = std::env::var("WOT_DIR").unwrap_or_else(|_| r"D:\Games\World_of_Tanks_EU".into());
        let l = compute_for_game(Path::new(&root)).expect("layouts computed");
        println!("{} layouts, errors: {:?}", l.layouts.len(), l.errors);
        for (c, entry, n) in [(70470436, "COMMON", 20), (-1148173994, "PLAYER_INFO", 7), (-518522172, "VEHICLE_ALL", 78), (946823519, "VEHICLE_ALL", 79)] {
            let lay = l.layouts.get(&c).unwrap_or_else(|| panic!("checksum {c} missing"));
            println!("{c} {} {} n={}", lay.entry, lay.mode, lay.names.len());
            assert_eq!(lay.entry, entry);
            assert_eq!(lay.names.len(), n);
            assert_eq!(lay.defaults.len(), n);
        }
        assert_eq!(l.layouts[&70470436].names[0], "arenaTypeID");
        assert_eq!(l.layouts[&-1148173994].names[0], "name");
        assert!(l.layouts[&-518522172].names.iter().any(|n| n == "damageDealt"));
        if let Ok(p) = std::env::var("R9_LAYOUTS_JSON") {
            let want: serde_json::Map<String, Value> = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
            for (c, w) in &want {
                let Ok(c) = c.parse::<i32>() else { continue };
                let lay = l.layouts.get(&c).unwrap_or_else(|| panic!("checksum {c} missing"));
                let names: Vec<String> = serde_json::from_value(w["names"].clone()).unwrap();
                assert_eq!(lay.names, names, "names of {c}");
                assert_eq!(lay.entry, w["entry"].as_str().unwrap());
            }
            assert_eq!(l.layouts.len(), want.keys().filter(|k| k.parse::<i32>().is_ok()).count());
            println!("all {} layouts match layouts.json", want.len());
        }
    }
}
