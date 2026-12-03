//! Developer tool: map, game mode, visibility mask, position extent and destroyed map objects of
//! replays (each destroyed object resolved to its models). `gameplay <replay>...`
use livereplay::gamedata::{find_game_dir, space, GameData};
use livereplay::replay::{battle::Battle, defs::Definitions};
use std::collections::BTreeMap;

fn main() -> anyhow::Result<()> {
    let gd = GameData::new(find_game_dir("").expect("game dir"));
    let defs = Definitions::load(&gd)?;
    let mut spaces: BTreeMap<String, Option<space::Space>> = BTreeMap::new();
    for f in std::env::args().skip(1) {
        let p = std::path::Path::new(&f);
        let b = match Battle::load(p, &gd, &defs) {
            Ok(b) => b,
            Err(e) => {
                println!("{}: {e}", p.display());
                continue;
            }
        };
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in b.vehicles.values() {
            for s in &v.track {
                lo = [lo[0].min(s.pos[0]), lo[1].min(s.pos[2])];
                hi = [hi[0].max(s.pos[0]), hi[1].max(s.pos[2])];
            }
        }
        println!(
            "{} map={} gameplay={} type={} mask={:#x} x {:.0}..{:.0} z {:.0}..{:.0} destroyed={}",
            p.file_name().unwrap().to_string_lossy(), b.map, b.gameplay_id, b.battle_type, b.visibility_mask, lo[0], hi[0], lo[1], hi[1], b.destroyed.len()
        );
        let sp = spaces
            .entry(b.map.clone())
            .or_insert_with(|| gd.read(&format!("{}.pkg", b.map), &format!("spaces/{}/space.bin", b.map)).and_then(|d| space::parse(&d)))
            .as_ref();
        let Some(sp) = sp else { continue };
        let by_raw: BTreeMap<u32, usize> = sp.instances.iter().enumerate().map(|(i, x)| (x.3, i)).collect();
        let mut what: BTreeMap<String, usize> = BTreeMap::new();
        for d in &b.destroyed {
            let names: Vec<String> = match sp.destructibles.get(&d.key) {
                None => vec!["(unknown key)".into()],
                Some(parts) => parts
                    .iter()
                    .map(|part| match part {
                        space::DestructiblePart::Tree(_) => "tree".to_string(),
                        space::DestructiblePart::Instance(i) => by_raw
                            .get(i)
                            .and_then(|&k| sp.models[sp.instances[k].0].0.clone())
                            .map(|s| s.split('/').take(3).collect::<Vec<_>>().join("/"))
                            .unwrap_or_else(|| "(no instance)".into()),
                    })
                    .collect(),
            };
            let mut names = names;
            names.dedup();
            if std::env::var_os("MODULES").is_some() && d.kind == livereplay::replay::battle::DestroyedKind::Module {
                let at = sp.destructibles.get(&d.key).and_then(|p| p.first()).and_then(|p| match p {
                    space::DestructiblePart::Instance(i) => by_raw.get(i).map(|&k| sp.instances[k].1),
                    _ => None,
                });
                let at = at.map(|m| format!("{:.0},{:.0}", m[12], m[14])).unwrap_or_default();
                println!("    module key={:#x} part={:?} t={:.0} at {at} {}", d.key, d.part_index(), d.t, names.join(" + "));
            }
            *what.entry(format!("{:?} -> {}", d.kind, names.join(" + "))).or_default() += 1;
        }
        for (w, n) in what {
            println!("    {n:4} {w}");
        }
    }
    Ok(())
}
