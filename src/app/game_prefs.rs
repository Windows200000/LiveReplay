//! What the game itself is set to, read from its `preferences.xml`: whether it saves battle
//! replays ("Battle replays": off, only the last one, or all).

use std::path::PathBuf;

/// The game's replay setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaySaving {
    /// No recording at all (nothing to watch live either).
    Off,
    /// Only `temp.wotreplay`, overwritten by the next battle: no finished replay files.
    Last,
    /// Every battle saved as its own replay file.
    All,
    /// The game's settings could not be read.
    Unknown,
}

impl ReplaySaving {
    /// Short name (also what the server is told).
    pub fn name(self) -> &'static str {
        match self {
            ReplaySaving::Off => "off",
            ReplaySaving::Last => "last",
            ReplaySaving::All => "all",
            ReplaySaving::Unknown => "unknown",
        }
    }
}

/// The game's settings files that may exist on this PC (Windows: the user's AppData; elsewhere
/// the game runs in Wine / Bottles, whose AppData is not looked through).
fn preference_files() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        v.push(PathBuf::from(appdata).join("Wargaming.net").join("WorldOfTanks").join("preferences.xml"));
    }
    v
}

/// The game's replay setting, from the first settings file found.
pub fn replay_saving() -> ReplaySaving {
    for p in preference_files() {
        if let Ok(text) = std::fs::read_to_string(&p) {
            if let Some(s) = parse_replay_saving(&text) {
                return s;
            }
        }
    }
    ReplaySaving::Unknown
}

/// `<replayEnabled>` of `preferences.xml`: a small Python value (pickle), base64 encoded; 0 = off,
/// 1 = only the last, 2 = all.
pub fn parse_replay_saving(xml: &str) -> Option<ReplaySaving> {
    let start = xml.find("<replayEnabled>")? + "<replayEnabled>".len();
    let end = start + xml[start..].find("</replayEnabled>")?;
    let raw = base64_decode(xml[start..end].trim())?;
    let n = pickled_int(&raw)?;
    Some(match n {
        0 => ReplaySaving::Off,
        1 => ReplaySaving::Last,
        2 => ReplaySaving::All,
        _ => ReplaySaving::Unknown,
    })
}

/// A pickled int: text form `I<digits>\n.`, or binary `\x80\x02K<byte>.` / `K<byte>.`.
fn pickled_int(b: &[u8]) -> Option<i64> {
    let b = if b.first() == Some(&0x80) { b.get(2..)? } else { b };
    match b.first()? {
        b'I' => std::str::from_utf8(&b[1..]).ok()?.split(['\n', '\r']).next()?.trim().parse().ok(),
        b'K' => b.get(1).map(|&x| x as i64),
        _ => None,
    }
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let s: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_replay_setting() {
        let xml = |v: &str| format!("<root><replayPrefs>\n<replayEnabled> {v} </replayEnabled>\n</replayPrefs></root>");
        // "I2\n." / "I1\n." / "I0\n." as the game writes them.
        assert_eq!(parse_replay_saving(&xml("STIKLg==")), Some(ReplaySaving::All));
        assert_eq!(parse_replay_saving(&xml("STEKLg==")), Some(ReplaySaving::Last));
        assert_eq!(parse_replay_saving(&xml("STAKLg==")), Some(ReplaySaving::Off));
        // Binary pickle: \x80\x02K\x01.
        assert_eq!(parse_replay_saving(&xml("gAJLAS4=")), Some(ReplaySaving::Last));
        assert_eq!(parse_replay_saving("<root/>"), None);
        assert_eq!(parse_replay_saving(&xml("!!")), None);
    }
}
