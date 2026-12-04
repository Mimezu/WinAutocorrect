// Build script: (1) compiles src/ui/shaders.hlsl to DXBC with the system d3dcompiler_47.dll, as
// Mosaic's build.rs does, so the app never compiles a shader at start; (2) renders the app icon
// (src/icon.rs, the same code the tray uses) into an .ico and embeds it as the exe's icon with
// embed-resource (Explorer, taskbar, Alt-Tab). Both only on Windows; a missing rc.exe just
// leaves the exe without an icon.
use std::path::PathBuf;

#[cfg(windows)]
fn compile(src: &str, entry: &str, target: &str) -> Vec<u8> {
    use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
    use windows::Win32::Graphics::Direct3D::ID3DBlob;
    use windows::core::PCSTR;
    let entry_c = format!("{entry}\0");
    let target_c = format!("{target}\0");
    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    let hr = unsafe { D3DCompile(src.as_ptr() as _, src.len(), PCSTR(c"shaders.hlsl".as_ptr().cast()), None, None, PCSTR(entry_c.as_ptr()), PCSTR(target_c.as_ptr()), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut errs)) };
    if let Err(e) = hr {
        let msg = errs.map(|b| unsafe { String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize())).into_owned() }).unwrap_or_default();
        panic!("shader {entry} failed: {e:?}\n{msg}");
    }
    let b = code.unwrap();
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() }
}

// the icon renderer, shared with the crate (no dependencies of its own)
#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

/// An .ico holding the icon at the usual sizes as 32-bit BMP entries (no PNG encoder needed).
fn ico(sizes: &[usize]) -> Vec<u8> {
    let mut out = vec![];
    let n = sizes.len() as u16;
    out.extend([0u8, 0, 1, 0]);
    out.extend(n.to_le_bytes());
    let mut images: Vec<Vec<u8>> = vec![];
    for &s in sizes {
        let rgba = icon::render_rgba(s, icon::Look::On);
        let mut img = vec![];
        // BITMAPINFOHEADER: the height counts the colour and the mask rows
        img.extend(40u32.to_le_bytes());
        img.extend((s as i32).to_le_bytes());
        img.extend((2 * s as i32).to_le_bytes());
        img.extend(1u16.to_le_bytes());
        img.extend(32u16.to_le_bytes());
        img.extend(0u32.to_le_bytes());
        img.extend(((s * s * 4) as u32).to_le_bytes());
        img.extend([0u8; 16]);
        // bottom-up BGRA, straight alpha (icons are not premultiplied)
        for y in (0..s).rev() {
            for x in 0..s {
                let i = (y * s + x) * 4;
                img.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
            }
        }
        // the AND mask: all visible (alpha does the work), rows padded to 32 bits
        let row = s.div_ceil(32) * 4;
        img.extend(vec![0u8; row * s]);
        images.push(img);
    }
    let mut offset = 6 + 16 * sizes.len();
    for (s, img) in sizes.iter().zip(&images) {
        let dim = |v: usize| if v >= 256 { 0u8 } else { v as u8 };
        out.extend([dim(*s), dim(*s), 0, 0]);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((img.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        offset += img.len();
    }
    for img in images {
        out.extend(img);
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ui/shaders.hlsl");
    println!("cargo:rerun-if-changed=src/icon.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    #[cfg(windows)]
    {
        let src = std::fs::read_to_string("src/ui/shaders.hlsl").unwrap();
        for (entry, target) in [("egui_vs", "vs_4_0"), ("egui_ps", "ps_4_0")] {
            std::fs::write(out.join(format!("{entry}.dxbc")), compile(&src, entry, target)).unwrap();
        }
        // the exe icon: drawn by the same code as the tray icon, then embedded
        let ico_path = out.join("app.ico");
        std::fs::write(&ico_path, ico(&[16, 24, 32, 48, 64, 256])).unwrap();
        let rc_path = out.join("app.rc");
        std::fs::write(&rc_path, format!("1 ICON \"{}\"\n", ico_path.display().to_string().replace('\\', "\\\\"))).unwrap();
        let _ = embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional();
    }
    #[cfg(not(windows))]
    {
        let _ = out;
    }
}
