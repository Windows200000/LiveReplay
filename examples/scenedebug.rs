//! Build a map scene into a throw-away cache (set LIVEREPLAY_DEBUG_OBJECTS=1 to list objects):
//! `scenedebug <map> <visibility mask, hex>` (e.g. 2 = the map's variant 1, Encounter on most maps)
use livereplay::gamedata::{cache3d::Cache3D, find_game_dir, GameData};

fn main() {
    let mut a = std::env::args().skip(1);
    let map = a.next().unwrap_or_else(|| "44_north_america".into());
    let mask = a.next().and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(1);
    let gd = GameData::new(find_game_dir("").expect("game dir"));
    let dir = std::env::temp_dir().join("livereplay-scenedebug");
    let _ = std::fs::remove_dir_all(&dir);
    let sc = Cache3D::at(dir).scene(&gd, &map, mask).expect("scene");
    let mut tags: std::collections::BTreeMap<u32, usize> = Default::default();
    for r in &sc.destructibles {
        *tags.entry(r[3]).or_default() += 1;
    }
    eprintln!("part tags (tag: ranges): {tags:x?}");
    let rubble: u32 = sc.destructibles.iter().filter(|r| r[3] & 0x8000 != 0).map(|r| r[2] / 3).sum();
    let parts: u32 = sc.destructibles.iter().filter(|r| r[3] & 0x8000 == 0).map(|r| r[2] / 3).sum();
    eprintln!(
        "objects: {} triangles, water {}, destructible ranges {} ({} intact / {} rubble triangles)",
        sc.objects.indices.len() / 3, sc.water.len(), sc.destructibles.len(), parts, rubble
    );
    eprintln!("trees: {} triangles from index {}", sc.trees[1] / 3, sc.trees[0]);
}
