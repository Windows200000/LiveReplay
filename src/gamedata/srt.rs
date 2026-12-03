//! SpeedTree files (`.srt`, "SRT 06.0.0") as far as the 3D view needs them: the bounds, the
//! textures, and the shape of the tree from its geometry.
//!
//! Layout used: a 16-byte version string, a u32, the bounding box (6 floats, Y up). The geometry
//! is a series of draws, each a vertex block directly followed by its u16 index block; vertex
//! positions are 3 half floats at the start of each vertex (the vertex size differs per draw). The
//! draw headers aren't decoded: a draw is found from its index block (a run of small u16s forming
//! triangles over `0..=max`) and the vertex size whose positions all lie in the bounds.

/// A tree's shape: horizontal rings (height, radius per direction) from the ground up, and the
/// top point. Directions: `sectors` evenly spaced, starting at +x, counter-clockwise seen from above.
pub struct Envelope {
    pub sectors: usize,
    pub rings: Vec<(f32, Vec<f32>)>,
    pub top: [f32; 3],
}

pub struct Srt {
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Vertex positions of all draws (all detail levels).
    pub points: Vec<[f32; 3]>,
    /// Texture file names (".dds") as written in the file, e.g. "Scots_Pine_AM.dds".
    pub textures: Vec<String>,
}

fn half(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    match e {
        0 => s * m * 2f32.powi(-24),
        31 => f32::NAN,
        _ => s * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

pub fn parse(d: &[u8]) -> Option<Srt> {
    if !d.starts_with(b"SRT ") {
        return None;
    }
    let f = |k: usize| d.get(20 + 4 * k..24 + 4 * k).map(|x| f32::from_le_bytes(x.try_into().unwrap()));
    let (a, b) = ([f(0)?, f(1)?, f(2)?], [f(3)?, f(4)?, f(5)?]);
    // (Some files have an axis the other way round.)
    let (min, max) = ([0, 1, 2].map(|k| a[k].min(b[k])), [0, 1, 2].map(|k| a[k].max(b[k])));
    if !(max[1] > 0.2 && max[1] < 80.0 && min.iter().zip(&max).all(|(a, b)| b - a < 80.0)) {
        return None;
    }
    let u16_at = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
    let pad = [0, 1, 2].map(|k| (max[k] - min[k]) * 0.05 + 0.05);
    let inside = |p: [f32; 3]| (0..3).all(|k| p[k].is_finite() && p[k] >= min[k] - pad[k] && p[k] <= max[k] + pad[k]);
    let mut points = Vec::new();
    let mut o = 0;
    while o + 2 <= d.len() {
        // An index block starts at vertex 0, and new vertices come in order (an index is never
        // far above the highest one so far). That also ends the block where the next vertex data
        // starts, even when it begins with small numbers.
        if u16_at(o) != 0 {
            o += 2;
            continue;
        }
        let mut e = o;
        let mut top = 0u16;
        while e + 2 <= d.len() {
            let v = u16_at(e);
            if v >= 16384 || v > top.saturating_add(64) {
                break;
            }
            top = top.max(v);
            e += 2;
        }
        let n = (e - o) / 2;
        let verts = top as usize + 1;
        // At least ten triangles over fewer vertices than indices, right after their vertices.
        let mut found = false;
        if n >= 30 && verts >= 4 && verts <= n {
            for stride in (8..=64).step_by(2) {
                let Some(vb) = o.checked_sub(verts * stride) else { break };
                let pos = |v: usize| [0, 1, 2].map(|k| half(u16_at(vb + v * stride + 2 * k)));
                if (0..verts).all(|v| inside(pos(v))) {
                    points.extend((0..verts).map(pos));
                    found = true;
                    break;
                }
            }
        }
        o = if found { e } else { o + 2 };
    }
    // Texture names: printable runs ending in ".dds".
    let mut textures = Vec::new();
    let mut start = None;
    for (i, &c) in d.iter().enumerate() {
        if (0x20..0x7f).contains(&c) {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            if let Ok(t) = std::str::from_utf8(&d[s..i]) {
                if t.len() > 4 && t.to_lowercase().ends_with(".dds") && !textures.iter().any(|x: &String| x == t) {
                    textures.push(t.to_string());
                }
            }
        }
    }
    Some(Srt { min, max, points, textures })
}

impl Srt {
    /// The leaf and bark colour maps ("..._AM.dds"; billboards and detail maps left out).
    pub fn leaf_and_bark(&self) -> (Option<&str>, Option<&str>) {
        let am = |t: &&String| {
            let l = t.to_lowercase();
            l.ends_with("_am.dds") && !l.contains("billboard") && !l.contains("_dam")
        };
        let leaf = self.textures.iter().filter(am).find(|t| !t.to_lowercase().contains("bark")).map(String::as_str);
        let bark = self.textures.iter().filter(am).find(|t| t.to_lowercase().contains("bark")).map(String::as_str);
        (leaf, bark)
    }

    /// The tree's outline: `rings` horizontal rings (the first on the ground, the others where
    /// the geometry is) of `sectors` radii each: in every direction, how far the tree reaches at
    /// that height (90th percentile of its points, so single twigs don't stick out).
    pub fn envelope(&self, rings: usize, sectors: usize) -> Option<Envelope> {
        if self.points.len() < 12 || rings < 2 || sectors < 3 {
            return None;
        }
        let y1 = self.points.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        if y1 <= 0.1 {
            return None;
        }
        // Ring heights: evenly from the ground to below the top (roots under ground count for
        // the lowest ring).
        let y0 = 0.0;
        let heights: Vec<f32> = (0..rings).map(|k| y0 + (y1 - y0) * k as f32 / rings as f32).collect();
        let mut out = Vec::with_capacity(rings);
        for (k, &h) in heights.iter().enumerate() {
            let lo = if k == 0 { f32::MIN } else { (heights[k - 1] + h) / 2.0 };
            let hi = heights.get(k + 1).map_or(y1, |n| (h + n) / 2.0);
            let mut per: Vec<Vec<f32>> = vec![Vec::new(); sectors];
            for p in self.points.iter().filter(|p| p[1] >= lo && p[1] <= hi.max(lo + 0.3)) {
                let a = p[2].atan2(p[0]).rem_euclid(std::f32::consts::TAU);
                let s = ((a / std::f32::consts::TAU * sectors as f32).round() as usize) % sectors;
                per[s].push((p[0] * p[0] + p[2] * p[2]).sqrt());
            }
            let mut radii: Vec<f32> = per
                .iter_mut()
                .map(|v| {
                    if v.is_empty() {
                        return f32::NAN;
                    }
                    v.sort_by(f32::total_cmp);
                    v[((v.len() - 1) as f32 * 0.9) as usize]
                })
                .collect();
            // Directions without points: their neighbours' mean (or the ring's).
            let known: Vec<f32> = radii.iter().copied().filter(|r| r.is_finite()).collect();
            let mean = if known.is_empty() { 0.1 } else { known.iter().sum::<f32>() / known.len() as f32 };
            for s in 0..sectors {
                if !radii[s].is_finite() {
                    let (a, b) = (radii[(s + sectors - 1) % sectors], radii[(s + 1) % sectors]);
                    radii[s] = match (a.is_finite(), b.is_finite()) {
                        (true, true) => (a + b) / 2.0,
                        (true, false) => a,
                        (false, true) => b,
                        _ => mean,
                    };
                }
            }
            out.push((h, radii.into_iter().map(|r| r.max(0.08)).collect()));
        }
        // Top: the centre of the highest points.
        let top_pts: Vec<&[f32; 3]> = self.points.iter().filter(|p| p[1] >= y1 - (y1 - y0) * 0.05).collect();
        let n = top_pts.len().max(1) as f32;
        let top = [top_pts.iter().map(|p| p[0]).sum::<f32>() / n, y1, top_pts.iter().map(|p| p[2]).sum::<f32>() / n];
        Some(Envelope { sectors, rings: out, top })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert!((half(0x4d48) - 21.125).abs() < 1e-3);
    }

    #[test]
    fn envelope_of_a_cone() {
        // Points on a cone: radius 3 at the bottom (y 2), 0 at the top (y 10), on a trunk.
        let mut points = vec![[0.1, 0.0, 0.0], [-0.1, 0.0, 0.0], [0.0, 0.0, 0.1], [0.0, 2.0, 0.1]];
        for i in 0..400 {
            let y = 2.0 + 8.0 * (i % 20) as f32 / 19.0;
            let r = 3.0 * (10.0 - y) / 8.0;
            let a = i as f32 * 0.7;
            points.push([r * a.cos(), y, r * a.sin()]);
        }
        let s = Srt { min: [-3.0, 0.0, -3.0], max: [3.0, 10.0, 3.0], points, textures: vec![] };
        let e = s.envelope(4, 6).unwrap();
        assert_eq!(e.rings.len(), 4);
        assert_eq!(e.rings[0].0, 0.0);
        // Wider low in the crown than high up.
        let mean = |k: usize| e.rings[k].1.iter().sum::<f32>() / 6.0;
        assert!(mean(1) > mean(3), "{} {}", mean(1), mean(3));
        assert!((e.top[1] - 10.0).abs() < 1e-3);
    }
}
