//! Developer tool: entity types created in a replay, and every AreaDestructibles / DestructibleEntity
//! property (at creation and on update) and method call. `destructibles <replay>`
use livereplay::gamedata::{find_game_dir, GameData};
use livereplay::replay::defs::{Cursor, Definitions, Val};
use livereplay::replay::file::{packets, ReplayFile};
use std::collections::{BTreeMap, HashMap};

fn show(v: &Val) -> String {
    let s = format!("{v:?}");
    if s.len() > 400 { format!("{}...", &s[..400]) } else { s }
}

fn main() {
    let f = std::env::args().nth(1).unwrap();
    let gd = GameData::new(find_game_dir("").unwrap());
    let defs = Definitions::load(&gd).unwrap();
    let rf = ReplayFile::open(std::path::Path::new(&f)).unwrap();
    let s = rf.packet_stream().unwrap();
    let mut types: HashMap<i32, u16> = HashMap::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<u32, usize> = BTreeMap::new();
    let watch = |name: &str| name.contains("estructible");
    for p in packets(&s) {
        let mut c = Cursor::new(p.payload);
        match p.kind {
            0x05 => {
                let (Some(id), Some(ty)) = (c.i32(), c.i16()) else { continue };
                let ty = ty as u16;
                types.insert(id, ty);
                let Some(def) = defs.by_type(ty) else { continue };
                *counts.entry(def.name.clone()).or_default() += 1;
                if !watch(&def.name) {
                    continue;
                }
                c.take(12);
                let pos = [c.f32().unwrap_or(0.0), c.f32().unwrap_or(0.0), c.f32().unwrap_or(0.0)];
                c.take(12);
                let (Some(_), Some(n)) = (c.u32(), c.u8()) else { continue };
                println!("{:7.1} CREATE {} id={id} at {:.0},{:.0},{:.0}", p.time, def.name, pos[0], pos[1], pos[2]);
                for _ in 0..n {
                    let Some(i) = c.u8() else { break };
                    let Some(prop) = def.client_props.get(i as usize) else { break };
                    let Some(v) = c.read(&prop.ty) else { break };
                    println!("          {} = {}", prop.name, show(&v));
                }
            }
            0x07 | 0x08 => {
                let (Some(id), Some(mid), Some(_)) = (c.i32(), c.u32(), c.u32()) else { continue };
                let Some(def) = types.get(&id).and_then(|t| defs.by_type(*t)) else { continue };
                if p.kind == 0x07 {
                    if !watch(&def.name) {
                        continue;
                    }
                    let Some(prop) = def.client_props.get(mid as usize) else { continue };
                    let v = c.read(&prop.ty);
                    println!("{:7.1} PROP {} id={id} {} = {}", p.time, def.name, prop.name, v.as_ref().map(show).unwrap_or_default());
                } else {
                    let Some(m) = def.client_methods.get(mid as usize) else { continue };
                    if !watch(&def.name) && !m.name.to_lowercase().contains("destruct") {
                        continue;
                    }
                    let v = m.decode(c.rest());
                    println!("{:7.1} CALL {}.{} id={id} {}", p.time, def.name, m.name, v.map(|v| v.iter().map(show).collect::<Vec<_>>().join(", ")).unwrap_or_default());
                }
            }
            _ => {
                // Other packet kinds addressed to a watched entity (first i32 = entity id).
                if let Some(id) = c.i32() {
                    if types.get(&id).and_then(|t| defs.by_type(*t)).is_some_and(|d| watch(&d.name)) {
                        *kinds.entry(p.kind).or_default() += 1;
                        if p.kind == 0x24 || kinds[&p.kind] <= 3 {
                            let h: Vec<String> = p.payload.iter().take(48).map(|b| format!("{b:02x}")).collect();
                            println!("{:7.1} KIND {:#x} id={id} {}", p.time, p.kind, h.join(" "));
                        }
                    }
                }
            }
        }
    }
    println!("other packet kinds for watched entities: {kinds:x?}");
    println!("entity types created: {counts:?}");
}
