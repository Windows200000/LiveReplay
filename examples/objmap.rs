//! Developer tool: the map's minimap with every placed building marked, green when shown for the
//! gameplay type, red when its game-mode mask hides it. Writes a PPM. `objmap <map> <gameplay> <out.ppm>`
use livereplay::gamedata::{find_game_dir, space, GameData};

fn main() {
    let mut a = std::env::args().skip(1);
    let map = a.next().unwrap();
    let gp: u32 = a.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let out = a.next().unwrap_or_else(|| "objmap.ppm".into());
    let gd = GameData::new(find_game_dir("").unwrap());
    let arena = gd.arena(&map).unwrap();
    // OBJMAP_MMAP=<file in the map's package> draws on another minimap (e.g. mmap_comp7.dds).
    let mut img = match std::env::var("OBJMAP_MMAP") {
        Ok(f) => livereplay::gamedata::dds::decode(&gd.read(&format!("{map}.pkg"), &format!("spaces/{map}/{f}")).unwrap()).unwrap(),
        Err(_) => gd.minimap(&arena).unwrap(),
    };
    let sp = space::parse(&gd.read(&format!("{map}.pkg"), &format!("spaces/{map}/space.bin")).unwrap()).unwrap();
    // OBJMAP_BBOX=x0,z0,x1,z1 for a minimap with another extent (e.g. comp7's).
    let bb: Vec<f32> = std::env::var("OBJMAP_BBOX").unwrap_or_default().split(',').filter_map(|v| v.parse().ok()).collect();
    let ([x0, z0], [x1, z1]) = if bb.len() == 4 { ([bb[0], bb[1]], [bb[2], bb[3]]) } else { (arena.bbox_min, arena.bbox_max) };
    let (w, h) = (img.width, img.height);
    for (mi, m, mask, _) in &sp.instances {
        let path = sp.models[*mi].0.as_deref().unwrap_or("");
        if !path.contains("/Buildings/") {
            continue;
        }
        let (u, v) = ((m[12] - x0) / (x1 - x0), (z1 - m[14]) / (z1 - z0));
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            continue;
        }
        let shown = mask & (1 << gp) != 0;
        let col = if shown { [0, 255, 0] } else { [255, 0, 0] };
        let (cx, cy) = ((u * w as f32) as i32, (v * h as f32) as i32);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (cx + dx, cy + dy);
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    let o = (y as usize * w + x as usize) * 4;
                    img.rgba[o..o + 3].copy_from_slice(&col);
                }
            }
        }
    }
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in img.rgba.chunks_exact(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(&out, ppm).unwrap();
    let mut masks: std::collections::BTreeMap<u32, usize> = Default::default();
    for (_, _, m, _) in &sp.instances {
        *masks.entry(*m).or_default() += 1;
    }
    for (m, n) in masks {
        println!("mask {m:#010x}: {n}");
    }
}
