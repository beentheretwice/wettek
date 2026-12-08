/// RGBA pixels for the pen icon at the given square size; shared by the egui
/// window icon (main.rs) and the build-time PE resource (build.rs includes
/// this file).
pub fn draw(size: usize) -> Vec<u8> {
    let s = size as f32;
    let mut rgba = vec![0u8; size * size * 4];
    for px in rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&[0x1C, 0x1C, 0x1E, 0xFF]);
    }
    let (ax, ay) = (0.72 * s, 0.16 * s);
    let (bx, by) = (0.28 * s, 0.59 * s);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let base_half_w = 4.5 / 64.0 * s;
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = ((px - ax) * dx + (py - ay) * dy) / len2;
            let tc = t.clamp(0.0, 1.0);
            let (cx, cy) = (ax + dx * tc, ay + dy * tc);
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let half_w = if tc > 0.75 { base_half_w * (1.0 - (tc - 0.75) / 0.25) } else { base_half_w };
            let i = (y * size + x) * 4;
            if (0.0..=1.0).contains(&t) && dist <= half_w {
                let col: [u8; 4] = if tc > 0.85 {
                    [0xE8, 0xE8, 0xED, 0xFF]
                } else {
                    [0x0A, 0x84, 0xFF, 0xFF]
                };
                rgba[i..i + 4].copy_from_slice(&col);
            }
            let (ly0, ly1) = ((50.0 / 64.0 * s) as usize, (54.0 / 64.0 * s).ceil() as usize);
            let (lx0, lx1) = ((14.0 / 64.0 * s) as usize, (50.0 / 64.0 * s) as usize);
            if (ly0..ly1.max(ly0 + 1)).contains(&y) && (lx0..lx1).contains(&x) {
                rgba[i..i + 4].copy_from_slice(&[0x40, 0x9C, 0xFF, 0xFF]);
            }
        }
    }
    rgba
}
