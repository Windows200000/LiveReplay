//! Minimal Python 2 pickle reader (protocols 0-2), enough for the plain data
//! (tuples, lists, dicts, numbers, strings) the server sends in `updateArena`.
//! Class instances / globals decode to `Py::Opaque`.

#[derive(Debug, Clone, PartialEq)]
pub enum Py {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// A Python 2 byte string that isn't valid UTF-8 (e.g. compressed data).
    Bytes(Vec<u8>),
    List(Vec<Py>),
    Dict(Vec<(Py, Py)>),
    Opaque,
}

impl Py {
    pub fn int(&self) -> i64 {
        match self {
            Py::Int(i) => *i,
            Py::Bool(b) => *b as i64,
            Py::Float(f) => *f as i64,
            _ => 0,
        }
    }
    pub fn float(&self) -> f64 {
        match self {
            Py::Float(f) => *f,
            Py::Int(i) => *i as f64,
            _ => 0.0,
        }
    }
    pub fn str(&self) -> &str {
        match self {
            Py::Str(s) => s,
            _ => "",
        }
    }
    pub fn items(&self) -> &[Py] {
        match self {
            Py::List(l) => l,
            _ => &[],
        }
    }
    pub fn at(&self, i: usize) -> &Py {
        self.items().get(i).unwrap_or(&Py::None)
    }
    pub fn get(&self, key: &str) -> Option<&Py> {
        match self {
            Py::Dict(d) => d.iter().find(|(k, _)| k.str() == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Byte string: text when it is UTF-8, raw bytes otherwise.
fn bytes(b: &[u8]) -> Py {
    match std::str::from_utf8(b) {
        Ok(s) => Py::Str(s.to_string()),
        Err(_) => Py::Bytes(b.to_vec()),
    }
}

/// Deepest nesting accepted (real data is a few levels deep; deeper input could overflow the stack
/// when the value is cloned, converted or dropped).
const MAX_DEPTH: u16 = 64;
/// Most values memo references (`h`/`j`/`g`/`2`) may copy in total: crafted input could otherwise
/// double its size with every reference.
const MAX_COPIED: usize = 2_000_000;

/// Number of values in `p` (itself included).
fn count(p: &Py) -> usize {
    match p {
        Py::List(l) => 1 + l.iter().map(count).sum::<usize>(),
        Py::Dict(d) => 1 + d.iter().map(|(k, v)| count(k) + count(v)).sum::<usize>(),
        _ => 1,
    }
}

/// Read a pickle. Malformed or hostile input (any file can be in the replays folder) gives `None`,
/// never a panic: nesting and copying are bounded, see [`MAX_DEPTH`] and [`MAX_COPIED`].
pub fn loads(b: &[u8]) -> Option<Py> {
    // The stack holds each value with its nesting depth (1 = not a container).
    let mut stack: Vec<(Py, u16)> = Vec::new();
    let mut marks: Vec<usize> = Vec::new();
    let mut memo: std::collections::HashMap<u32, (Py, u16)> = std::collections::HashMap::new();
    let mut copied = 0usize;
    let mut p = 0usize;
    let take = |p: &mut usize, n: usize| -> Option<&[u8]> {
        let s = b.get(*p..p.checked_add(n)?)?;
        *p += n;
        Some(s)
    };
    let line = |p: &mut usize| -> Option<String> {
        let end = b.get(*p..)?.iter().position(|&c| c == b'\n')?;
        let s = String::from_utf8_lossy(&b[*p..*p + end]).into_owned();
        *p += end + 1;
        Some(s)
    };
    let u32le = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let since_mark = |stack: &mut Vec<(Py, u16)>, marks: &mut Vec<usize>| -> Option<Vec<(Py, u16)>> {
        let m = marks.pop()?;
        (m <= stack.len()).then(|| stack.split_off(m))
    };
    // A container of these items, with its depth (None: too deep).
    let wrap = |items: Vec<(Py, u16)>| -> Option<(Py, u16)> {
        let d = items.iter().map(|i| i.1).max().unwrap_or(0) + 1;
        (d <= MAX_DEPTH).then(|| (Py::List(items.into_iter().map(|i| i.0).collect()), d))
    };
    let dict = |items: Vec<(Py, u16)>| -> Option<(Py, u16)> {
        let d = items.iter().map(|i| i.1).max().unwrap_or(0) + 1;
        if d > MAX_DEPTH {
            return None;
        }
        let mut it = items.into_iter().map(|i| i.0);
        let mut pairs = Vec::new();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            pairs.push((k, v));
        }
        Some((Py::Dict(pairs), d))
    };
    // A copy of a value (memo reference, DUP), within the copy budget.
    let copy = |v: &(Py, u16), copied: &mut usize| -> Option<(Py, u16)> {
        *copied += count(&v.0);
        (*copied <= MAX_COPIED).then(|| v.clone())
    };
    let leaf = |v: Py| (v, 1u16);

    loop {
        let op = *b.get(p)?;
        p += 1;
        match op {
            0x80 => p += 1,                                        // PROTO
            b'.' => return stack.pop().map(|v| v.0),               // STOP
            b'(' => marks.push(stack.len()),                       // MARK
            b'N' => stack.push(leaf(Py::None)),
            0x88 => stack.push(leaf(Py::Bool(true))),
            0x89 => stack.push(leaf(Py::Bool(false))),
            b'J' => stack.push(leaf(Py::Int(i32::from_le_bytes(take(&mut p, 4)?.try_into().ok()?) as i64))),
            b'K' => stack.push(leaf(Py::Int(take(&mut p, 1)?[0] as i64))),
            b'M' => stack.push(leaf(Py::Int(u16::from_le_bytes(take(&mut p, 2)?.try_into().ok()?) as i64))),
            0x8a | 0x8b => {
                // LONG1 / LONG4: little-endian two's complement
                let n = if op == 0x8a { take(&mut p, 1)?[0] as usize } else { u32le(take(&mut p, 4)?) as usize };
                let bytes = take(&mut p, n)?;
                let mut v: i128 = 0;
                for (i, x) in bytes.iter().enumerate().take(16) {
                    v |= (*x as i128) << (8 * i);
                }
                if n > 0 && n < 16 && bytes[n - 1] & 0x80 != 0 {
                    v -= 1i128 << (8 * n);
                }
                stack.push(leaf(Py::Int(v as i64)));
            }
            b'I' => {
                let s = line(&mut p)?;
                stack.push(leaf(match s.as_str() {
                    "00" => Py::Bool(false),
                    "01" => Py::Bool(true),
                    _ => Py::Int(s.trim().parse().ok()?),
                }));
            }
            b'L' => stack.push(leaf(Py::Int(line(&mut p)?.trim_end_matches('L').parse().unwrap_or(0)))),
            b'F' => stack.push(leaf(Py::Float(line(&mut p)?.trim().parse().ok()?))),
            b'G' => stack.push(leaf(Py::Float(f64::from_be_bytes(take(&mut p, 8)?.try_into().ok()?)))),
            b'U' => {
                let n = take(&mut p, 1)?[0] as usize;
                stack.push(leaf(bytes(take(&mut p, n)?)));
            }
            b'T' => {
                let n = u32le(take(&mut p, 4)?) as usize;
                stack.push(leaf(bytes(take(&mut p, n)?)));
            }
            b'X' => {
                let n = u32le(take(&mut p, 4)?) as usize;
                stack.push(leaf(Py::Str(String::from_utf8_lossy(take(&mut p, n)?).into_owned())));
            }
            b'S' | b'V' => {
                let s = line(&mut p)?;
                stack.push(leaf(Py::Str(s.trim_matches(|c| c == '\'' || c == '"').to_string())));
            }
            b')' | b']' => stack.push((Py::List(vec![]), 1)),
            b'}' => stack.push((Py::Dict(vec![]), 1)),
            b't' | b'l' => {
                let items = since_mark(&mut stack, &mut marks)?;
                stack.push(wrap(items)?);
            }
            0x85..=0x87 => {
                let n = (op - 0x84) as usize;
                let items = stack.split_off(stack.len().checked_sub(n)?);
                stack.push(wrap(items)?);
            }
            b'a' => {
                let v = stack.pop()?;
                if let Some((Py::List(l), d)) = stack.last_mut() {
                    *d = (*d).max(v.1 + 1);
                    if *d > MAX_DEPTH {
                        return None;
                    }
                    l.push(v.0);
                }
            }
            b'e' => {
                let items = since_mark(&mut stack, &mut marks)?;
                if let Some((Py::List(l), d)) = stack.last_mut() {
                    *d = (*d).max(items.iter().map(|i| i.1).max().unwrap_or(0) + 1);
                    if *d > MAX_DEPTH {
                        return None;
                    }
                    l.extend(items.into_iter().map(|i| i.0));
                }
            }
            b'd' => {
                let items = since_mark(&mut stack, &mut marks)?;
                stack.push(dict(items)?);
            }
            b's' => {
                let v = stack.pop()?;
                let k = stack.pop()?;
                if let Some((Py::Dict(dd), d)) = stack.last_mut() {
                    *d = (*d).max(v.1.max(k.1) + 1);
                    if *d > MAX_DEPTH {
                        return None;
                    }
                    dd.push((k.0, v.0));
                }
            }
            b'u' => {
                let items = since_mark(&mut stack, &mut marks)?;
                let (more, md) = dict(items)?;
                if let (Some((Py::Dict(dd), d)), Py::Dict(more)) = (stack.last_mut(), more) {
                    *d = (*d).max(md);
                    dd.extend(more);
                }
            }
            b'q' | b'r' | b'p' => {
                let k = match op {
                    b'q' => take(&mut p, 1)?[0] as u32,
                    b'r' => u32le(take(&mut p, 4)?),
                    _ => line(&mut p)?.trim().parse().ok()?,
                };
                let v = copy(stack.last()?, &mut copied)?;
                memo.insert(k, v);
            }
            b'h' | b'j' | b'g' => {
                let k = match op {
                    b'h' => take(&mut p, 1)?[0] as u32,
                    b'j' => u32le(take(&mut p, 4)?),
                    _ => line(&mut p)?.trim().parse().ok()?,
                };
                let v = copy(memo.get(&k)?, &mut copied)?;
                stack.push(v);
            }
            b'c' => {
                line(&mut p)?;
                line(&mut p)?;
                stack.push(leaf(Py::Opaque));
            }
            b'R' | 0x81 => {
                stack.pop()?;
                stack.pop()?;
                stack.push(leaf(Py::Opaque));
            }
            b'b' | b'0' => {
                stack.pop()?;
            }
            b'2' => {
                let v = copy(stack.last()?, &mut copied)?;
                stack.push(v);
            }
            b'1' => {
                since_mark(&mut stack, &mut marks)?;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod hostile_tests {
    use super::loads;

    #[test]
    fn malformed_input_gives_none_not_a_panic() {
        // Pops below a mark.
        assert!(loads(b"(d(0t.").is_none());
        // Doubling through memo references.
        let mut b = b"]q\x00".to_vec();
        for _ in 0..60 {
            b.extend_from_slice(b"h\x00h\x00\x86q\x00");
        }
        b.push(b'.');
        assert!(loads(&b).is_none());
        // Very deep nesting.
        let mut b = b"]".to_vec();
        b.extend(std::iter::repeat(0x85u8).take(100_000));
        b.push(b'.');
        assert!(loads(&b).is_none());
        // Normal data still reads.
        assert_eq!(loads(b"(K\x01K\x02t.").map(|v| v.items().len()), Some(2));
    }
}

/// A pickled value as JSON (dict keys as text; opaque values as null).
pub fn to_json(p: &Py) -> serde_json::Value {
    use serde_json::Value;
    match p {
        Py::None | Py::Opaque | Py::Bytes(_) => Value::Null,
        Py::Bool(b) => Value::Bool(*b),
        Py::Int(i) => Value::from(*i),
        Py::Float(f) => serde_json::Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
        Py::Str(s) => Value::String(s.clone()),
        Py::List(l) => Value::Array(l.iter().map(to_json).collect()),
        Py::Dict(d) => Value::Object(d.iter().map(|(k, v)| (match k { Py::Str(s) => s.clone(), k => k.int().to_string() }, to_json(v))).collect()),
    }
}
