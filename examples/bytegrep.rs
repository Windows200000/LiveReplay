//! Developer tool: files in game packages containing a byte string, with the readable text around
//! each hit. `bytegrep <pkg name part> <needle>`
use livereplay::gamedata::find_game_dir;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let needle = a[1].as_bytes();
    let dir = find_game_dir("").unwrap().join("res").join("packages");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.contains(&a[0]) || !n.ends_with(".pkg") {
            continue;
        }
        let Ok(p) = livereplay::gamedata::pkg::Pkg::open(&e.path()) else { continue };
        let names: Vec<String> = p.names().map(|s| s.to_string()).collect();
        for f in names {
            let Some(b) = p.read(&f) else { continue };
            let mut hits = 0;
            for i in 0..b.len().saturating_sub(needle.len()) {
                if &b[i..i + needle.len()] == needle {
                    hits += 1;
                    if hits > 6 {
                        break;
                    }
                    let ctx: String = b[i.saturating_sub(80)..(i + needle.len() + 80).min(b.len())]
                        .iter()
                        .map(|&c| if (32..127).contains(&c) { c as char } else { '.' })
                        .collect();
                    println!("{n}:{f}: {ctx}");
                }
            }
        }
    }
}
