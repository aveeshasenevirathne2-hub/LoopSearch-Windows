use std::fs;
use std::io::Write;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let assets_dir = Path::new("assets");
    if !assets_dir.exists() {
        fs::create_dir_all(assets_dir).expect("failed to create assets directory");
    }

    let ico_path = assets_dir.join("loopsearch.ico");
    if !ico_path.exists() {
        generate_ico(&ico_path).expect("failed to generate assets/loopsearch.ico");
    }

    let manifest_path = assets_dir.join("app.manifest");
    if !manifest_path.exists() {
        fs::write(&manifest_path, DPI_MANIFEST).expect("failed to write assets/app.manifest");
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon(ico_path.to_str().expect("valid utf-8 icon path"));
        res.set_manifest_file(manifest_path.to_str().expect("valid utf-8 manifest path"));
        res.set("ProductName", "LoopSearch");
        res.set("FileDescription", "LoopSearch — Liquid Glass Screen Search & Offline OCR");
        res.set("LegalCopyright", "LoopSearch");
        res.compile().expect("failed to compile Windows resources");
    }
}

const DPI_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="LoopSearch.App" type="win32"/>
  <description>LoopSearch</description>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

/// Programmatically generates a multi-resolution `.ico` (16x16, 32x32, 48x48, 256x256)
/// using uncompressed 32-bit BGRA DIB bitmaps with AND masks so zero external assets
/// or PNG encoder crates are required in `build.rs`.
fn generate_ico(path: &Path) -> std::io::Result<()> {
    let sizes: &[u32] = &[16, 32, 48, 256];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &size in sizes {
        images.push((size, build_ico_dib(size)));
    }

    let mut out = Vec::new();
    // ICONDIR header (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // Type = 1 (ICO)
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6u32 + (images.len() as u32) * 16;
    for (size, dib) in &images {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim); // Width
        out.push(dim); // Height
        out.push(0);   // ColorCount
        out.push(0);   // Reserved
        out.extend_from_slice(&1u16.to_le_bytes());  // Planes
        out.extend_from_slice(&32u16.to_le_bytes()); // BitCount
        out.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += dib.len() as u32;
    }

    for (_, dib) in &images {
        out.extend_from_slice(dib);
    }

    let mut file = fs::File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}

fn build_ico_dib(size: u32) -> Vec<u8> {
    let w = size as i32;
    let h = size as i32;
    let pixel_bytes = (w * h * 4) as usize;
    let and_row_bytes = (((w + 31) / 32) * 4) as usize;
    let and_bytes = and_row_bytes * (h as usize);

    let mut dib = Vec::with_capacity(40 + pixel_bytes + and_bytes);
    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&w.to_le_bytes());     // biWidth
    dib.extend_from_slice(&(h * 2).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes());  // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes());  // biCompression (BI_RGB)
    dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());  // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes());  // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes());  // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes());  // biClrImportant

    let half = size as f32 * 0.5;
    let outer_r = size as f32 * 0.46;
    let ring_r = size as f32 * 0.27;
    let ring_thickness = (size as f32 * 0.085).max(1.2);

    // DIB is bottom-up
    for y in (0..h).rev() {
        for x in 0..w {
            let dx = x as f32 + 0.5 - half;
            let dy = y as f32 + 0.5 - half;
            let dist = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx); // -PI..PI

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            // Obsidian circular squircle backdrop
            let bg_alpha = smoothstep(outer_r + 1.0, outer_r - 1.0, dist);
            if bg_alpha > 0.0 {
                r = 6.0;
                g = 10.0;
                b = 22.0;
                a = 242.0 * bg_alpha;

                // Subtle specular rim near outer edge
                let rim = smoothstep(1.4, 0.0, (dist - (outer_r - 1.2)).abs());
                let top_bias = ((-dy / outer_r) * 0.5 + 0.5).clamp(0.0, 1.0);
                let rim_alpha = rim * (0.18 + 0.45 * top_bias);
                r = lerp(r, 224.0, rim_alpha);
                g = lerp(g, 240.0, rim_alpha);
                b = lerp(b, 255.0, rim_alpha);
            }

            // Luminous cyan -> indigo -> violet search loop ring
            let ring_dist = (dist - ring_r).abs();
            let ring_core = smoothstep(ring_thickness + 0.8, ring_thickness * 0.35, ring_dist);
            let ring_glow = smoothstep(ring_thickness * 3.2, ring_thickness * 0.4, ring_dist) * 0.55;

            let t = ((angle + std::f32::consts::PI) / (2.0 * std::f32::consts::PI)).clamp(0.0, 1.0);
            let (lr, lg, lb) = gradient_cyan_indigo_violet(t);

            if ring_glow > 0.0 && bg_alpha > 0.0 {
                r = lerp(r, lr, ring_glow * 0.65);
                g = lerp(g, lg, ring_glow * 0.65);
                b = lerp(b, lb, ring_glow * 0.65);
            }

            if ring_core > 0.0 {
                r = lerp(r, lr, ring_core);
                g = lerp(g, lg, ring_core);
                b = lerp(b, lb, ring_core);
                a = a.max(255.0 * ring_core);
            }

            // BGRA byte order
            dib.push(b.clamp(0.0, 255.0) as u8);
            dib.push(g.clamp(0.0, 255.0) as u8);
            dib.push(r.clamp(0.0, 255.0) as u8);
            dib.push(a.clamp(0.0, 255.0) as u8);
        }
    }

    // AND mask (all 0s; 32-bit alpha channel handles transparency)
    dib.resize(dib.len() + and_bytes, 0);
    dib
}

fn gradient_cyan_indigo_violet(t: f32) -> (f32, f32, f32) {
    // #38BDF8 (56, 189, 248) -> #818CF8 (129, 140, 248) -> #C084FC (192, 132, 252)
    if t < 0.5 {
        let u = t * 2.0;
        (lerp(56.0, 129.0, u), lerp(189.0, 140.0, u), lerp(248.0, 248.0, u))
    } else {
        let u = (t - 0.5) * 2.0;
        (lerp(129.0, 192.0, u), lerp(140.0, 132.0, u), lerp(248.0, 252.0, u))
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return 0.0;
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
