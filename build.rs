include!("src/icon.rs");

fn ico_from_rgba(images: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let n = images.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    let header_len = 6 + 16 * images.len();
    let mut offset = header_len as u32;
    let mut blobs = Vec::new();
    for (size, rgba) in images {
        let w = *size as u32;
        let xor_size = w * w * 4;
        let mask_row = ((w + 31) / 32) * 4;
        let mask_size = mask_row * w;
        let blob_size = 40 + xor_size + mask_size;
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&blob_size.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += blob_size as u32;

        let mut blob = Vec::with_capacity(blob_size as usize);
        blob.extend_from_slice(&40u32.to_le_bytes());
        blob.extend_from_slice(&(w as i32).to_le_bytes());
        blob.extend_from_slice(&((w * 2) as i32).to_le_bytes());
        blob.extend_from_slice(&1u16.to_le_bytes());
        blob.extend_from_slice(&32u16.to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        blob.extend_from_slice(&(xor_size + mask_size).to_le_bytes());
        blob.extend_from_slice(&0i32.to_le_bytes());
        blob.extend_from_slice(&0i32.to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        for row in (0..*size).rev() {
            for col in 0..*size {
                let i = (row * size + col) * 4;
                blob.push(rgba[i + 2]);
                blob.push(rgba[i + 1]);
                blob.push(rgba[i]);
                blob.push(rgba[i + 3]);
            }
        }
        blob.extend(std::iter::repeat(0u8).take(mask_size as usize));
        blobs.push(blob);
    }
    for blob in blobs {
        out.extend_from_slice(&blob);
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let images: Vec<(usize, Vec<u8>)> =
        [16usize, 24, 32, 48, 64].iter().map(|s| (*s, draw(*s))).collect();
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let ico_path = std::path::Path::new(&out_dir).join("app.ico");
    std::fs::write(&ico_path, ico_from_rgba(&images)).expect("write ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("ico path"));
    if let Err(e) = res.compile() {
        panic!("resource compile failed: {e}");
    }
}
