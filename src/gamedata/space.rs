//! `spaces/<map>/space.bin` (BigWorld "BWTB" compiled space): the placed static models
//! (buildings, bunkers, rocks, ...) and water bodies.
//!
//! Layout: header `BWTB`, version, then a table of sections (tag, version, u64 offset,
//! u64 size). Sections are sequences of arrays (u32 element size, u32 count, data).

use std::collections::HashMap;

pub struct Space {
    /// (model index, column-major 4x4 transform, visibility mask: bit N = the map's variant N
    /// (see `visibility_bit`), index in space.bin's instance table)
    pub instances: Vec<(usize, [f32; 16], u32, u32)>,
    /// Destructible objects (`WGDE`): (chunk id << 16 | index in the chunk) -> its parts, as the
    /// game numbers them in `AreaDestructibles` (see `replay::battle::Destroyed`).
    pub destructibles: HashMap<u32, Vec<DestructiblePart>>,
    /// Model primitives path (".primitives", without "_processed") and local bounds.
    pub models: Vec<(Option<String>, [f32; 3], [f32; 3])>,
    /// Per model: what it draws at full detail, as (index section name, primitive group). Several
    /// models can share one .primitives file, each drawing only some of its groups (a building
    /// is one model per part). Empty: unknown, draw everything.
    pub model_groups: Vec<Vec<(String, u32)>>,
    /// Water bodies: (min, max) boxes; the surface is at `min.y`.
    pub water: Vec<([f32; 3], [f32; 3])>,
    /// SpeedTrees (`SpTr`), indexed by `DestructiblePart::Tree`.
    pub trees: Vec<Tree>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestructiblePart {
    /// Index in space.bin's instance table (`Space::instances[..].3`).
    Instance(u32),
    /// Index in space.bin's SpeedTree table.
    Tree(u32),
}

/// The visibility bit of a game mode on a map: `spaceVisibilityFlags` in the map's
/// `space.settings` (tag = gameplay name, e.g. "domination" -> bit 1, "comp7" -> bit 2 on
/// Prokhorovka). None when the map doesn't list the mode.
pub fn visibility_bit(settings: &super::pxml::Node, gameplay: &str) -> Option<u32> {
    settings
        .child("spaceVisibilityFlags")?
        .children
        .iter()
        .find(|t| t.child_text("tag").map(str::trim) == Some(gameplay))
        .and_then(|t| t.child_text("bitIndex")?.trim().parse().ok())
        .filter(|&b: &u32| b < 32)
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn f32_at(b: &[u8], o: usize) -> Option<f32> {
    u32_at(b, o).map(f32::from_bits)
}

/// The arrays of one section: (element size, count, data).
fn arrays<'a>(b: &'a [u8], off: usize, size: usize) -> Vec<(usize, usize, &'a [u8])> {
    let mut out = Vec::new();
    let mut p = off;
    while p + 8 <= off + size {
        let (Some(es), Some(n)) = (u32_at(b, p), u32_at(b, p + 4)) else { break };
        let (es, n) = (es as usize, n as usize);
        let Some(data) = es.checked_mul(n).and_then(|len| b.get(p + 8..p + 8 + len)) else { break };
        if es * n > size {
            break;
        }
        out.push((es, n, data));
        p += 8 + es * n;
    }
    out
}

pub fn parse(b: &[u8]) -> Option<Space> {
    if b.get(0..4)? != b"BWTB" {
        return None;
    }
    let n = u32_at(b, 20)? as usize;
    let mut sections: HashMap<String, (usize, usize)> = HashMap::new();
    for i in 0..n {
        let o = 24 + i * 24;
        let tag = String::from_utf8_lossy(b.get(o..o + 4)?).into_owned();
        let off = u64::from_le_bytes(b.get(o + 8..o + 16)?.try_into().ok()?) as usize;
        let size = u64::from_le_bytes(b.get(o + 16..o + 24)?.try_into().ok()?) as usize;
        sections.insert(tag, (off, size));
    }

    // String table: entries (key, offset, length), then u32 blob size + blob.
    let mut strings: HashMap<u32, String> = HashMap::new();
    if let Some(&(off, _)) = sections.get("BWST") {
        let es = u32_at(b, off)? as usize;
        let cnt = u32_at(b, off + 4)? as usize;
        let blob = off + 8 + es * cnt + 4;
        for i in 0..cnt {
            let e = off + 8 + i * es;
            let (k, so, len) = (u32_at(b, e)?, u32_at(b, e + 4)? as usize, u32_at(b, e + 8)? as usize);
            if let Some(s) = b.get(blob + so..blob + so + len) {
                strings.insert(k, String::from_utf8_lossy(s).into_owned());
            }
        }
    }

    // Models: array 2 = bounds min(3) max(3) + primitives path key.
    let mut models = Vec::new();
    if let Some(&(off, size)) = sections.get("BSMO") {
        if let Some(&(es, cnt, d)) = arrays(b, off, size).get(2) {
            for i in 0..cnt {
                let e = i * es;
                let f = |k: usize| f32_at(d, e + 4 * k).unwrap_or(0.0);
                let path = u32_at(d, e + 24).and_then(|k| strings.get(&k)).cloned();
                models.push((path, [f(0), f(1), f(2)], [f(3), f(4), f(5)]));
            }
        }
    }
    // Render items: array 0 = per model its LOD levels (first, last) into array 8; array 8 = per
    // level its items (first, last) into array 9; array 9 = items (.., .., .., primitive group,
    // vertices section key, indices section key, ..). Level 0 is full detail.
    let mut model_groups = vec![Vec::new(); models.len()];
    if let Some(&(off, size)) = sections.get("BSMO") {
        let a = arrays(b, off, size);
        if let (Some(&(8, nm, lods)), Some(&(8, nl, levels)), Some(&(28, ni, items))) = (a.first(), a.get(8), a.get(9)) {
            for (i, out) in model_groups.iter_mut().enumerate().take(nm) {
                let Some(lod0) = u32_at(lods, i * 8).map(|v| v as usize).filter(|&l| l < nl) else { continue };
                let (Some(first), Some(last)) = (u32_at(levels, lod0 * 8), u32_at(levels, lod0 * 8 + 4)) else { continue };
                for it in first as usize..=(last as usize).min(ni.saturating_sub(1)) {
                    let (Some(group), Some(ikey)) = (u32_at(items, it * 28 + 12), u32_at(items, it * 28 + 20)) else { continue };
                    // The key names "<model>.primitives/<section>": keep the section.
                    if let Some(name) = strings.get(&ikey) {
                        out.push((name.rsplit('/').next().unwrap_or(name).to_string(), group));
                    }
                }
            }
        }
    }

    // Instances: array 0 = transforms, array 2 = game-mode mask, array 3 = (model index, flags).
    let mut instances = Vec::new();
    if let Some(&(off, size)) = sections.get("BSMI") {
        let a = arrays(b, off, size);
        if let (Some(&(tes, tcnt, td)), Some(&(mes, mcnt, md))) = (a.first(), a.get(3)) {
            let masks = a.get(2).filter(|m| m.0 == 4 && m.1 == tcnt);
            for i in 0..tcnt.min(mcnt) {
                let mut m = [0f32; 16];
                for (k, v) in m.iter_mut().enumerate() {
                    *v = f32_at(td, i * tes + 4 * k).unwrap_or(0.0);
                }
                let idx = u32_at(md, i * mes).unwrap_or(u32::MAX) as usize;
                let mask = masks.and_then(|m| u32_at(m.2, i * 4)).unwrap_or(u32::MAX);
                if idx < models.len() {
                    instances.push((idx, m, mask, i as u32));
                }
            }
        }
    }

    // Water: array 0 = one entry per body, starting with its box.
    let mut water = Vec::new();
    if let Some(&(off, size)) = sections.get("BWWa") {
        if let Some(&(es, cnt, d)) = arrays(b, off, size).first() {
            for i in 0..cnt {
                let f = |k: usize| f32_at(d, i * es + 4 * k).unwrap_or(0.0);
                water.push(([f(0), f(1), f(2)], [f(3), f(4), f(5)]));
            }
        }
    }
    // Destructibles: array 0 = per chunk (chunk id, first, count) into array 1; array 1 = per
    // destructible an inclusive range (first, last; first > last = none) into array 2; array 2 =
    // parts: an instance index, or with bit 31 set a SpeedTree index.
    let mut destructibles: HashMap<u32, Vec<DestructiblePart>> = HashMap::new();
    if let Some(&(off, size)) = sections.get("WGDE") {
        let a = arrays(b, off, size);
        if let (Some(&(12, nc, chunks)), Some(&(8, nd, ranges)), Some(&(4, np, parts))) = (a.first(), a.get(1), a.get(2)) {
            for ci in 0..nc {
                let (Some(chunk), Some(first), Some(count)) = (u32_at(chunks, ci * 12), u32_at(chunks, ci * 12 + 4), u32_at(chunks, ci * 12 + 8)) else { continue };
                for k in 0..count.min(0x10000) {
                    let d = (first + k) as usize;
                    if d >= nd {
                        break;
                    }
                    let (Some(p0), Some(p1)) = (u32_at(ranges, d * 8), u32_at(ranges, d * 8 + 4)) else { continue };
                    let list: Vec<DestructiblePart> = (p0..=p1)
                        .take_while(|&p| (p as usize) < np)
                        .filter_map(|p| u32_at(parts, p as usize * 4))
                        .map(|v| if v & 0x8000_0000 != 0 { DestructiblePart::Tree(v & 0x7fff_ffff) } else { DestructiblePart::Instance(v) })
                        .collect();
                    if !list.is_empty() {
                        destructibles.insert((chunk & 0xffff) << 16 | k, list);
                    }
                }
            }
        }
    }
    // SpeedTrees: array 0 = per tree a column-major 4x4 transform, the .srt path key, two u32s
    // and the visibility mask (same bits as the instance masks).
    let mut trees = Vec::new();
    if let Some(&(off, size)) = sections.get("SpTr") {
        if let Some(&(es, cnt, d)) = arrays(b, off, size).first().filter(|a| a.0 >= 80) {
            for i in 0..cnt {
                let e = i * es;
                let mut m = [0f32; 16];
                for (k, v) in m.iter_mut().enumerate() {
                    *v = f32_at(d, e + 4 * k).unwrap_or(0.0);
                }
                let path = u32_at(d, e + 64).and_then(|k| strings.get(&k)).cloned().unwrap_or_default();
                let mask = u32_at(d, e + 76).unwrap_or(u32::MAX);
                trees.push(Tree { transform: m, path, mask });
            }
        }
    }
    Some(Space { instances, destructibles, models, model_groups, water, trees })
}

/// A placed SpeedTree (tree, bush, sunflowers, ...).
pub struct Tree {
    /// Column-major 4x4 transform.
    pub transform: [f32; 16],
    /// ".srt" path, e.g. "vegetation/Conifers/Scots_Pine/Scots_Pine_22m.srt".
    pub path: String,
    /// Visibility mask, like `Space::instances[..].2`.
    pub mask: u32,
}
