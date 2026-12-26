//! Generates the app icon (`app.ico`, 16/24/32/48/64/256 px) from the design
//! glyph, two overlapping tiles (phone in front of a screen) on a cobalt
//! rounded square, and embeds it as resource 1. Drawn procedurally with 4x4
//! supersampling so there is no binary asset to keep in sync.

use std::{env, fs, path::PathBuf};

/// Signed distance-ish coverage test for a rounded rectangle (unit square coords).
fn in_rrect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, rad: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    let cx = x.clamp(l + rad, r - rad);
    let cy = y.clamp(t + rad, b - rad);
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= rad * rad
}

/// What a tray icon adds in its bottom-right corner; the shapes differ, so colour is not needed to tell them apart.
#[derive(Clone, Copy, PartialEq)]
enum Badge {
    /// The app icon, and the tray's "connected".
    None,
    /// A cross: not connected.
    Cross,
    /// Two bars: paused.
    Bars,
    /// A dot: something is being shared.
    Dot,
}

/// The badge's pixel at (x, y), if the badge covers it: a white disc with a cobalt mark.
fn badge(kind: Badge, x: f32, y: f32) -> Option<[f32; 4]> {
    const C: f32 = 0.68;
    const R: f32 = 0.32;
    let (dx, dy) = (x - C, y - C);
    let d = (dx * dx + dy * dy).sqrt();
    if kind == Badge::None || d > R {
        return None;
    }
    let mark = match kind {
        Badge::None => false,
        Badge::Cross => dx.abs() < 0.18 && dy.abs() < 0.18 && (dx.abs() - dy.abs()).abs() < 0.07,
        Badge::Bars => (0.05..0.15).contains(&dx.abs()) && dy.abs() < 0.18,
        Badge::Dot => d < 0.17,
    };
    Some(if mark {
        [0xC9 as f32, 0x46 as f32, 0x24 as f32, 255.0]
    } else {
        [0xFF as f32, 0xF7 as f32, 0xF5 as f32, 255.0]
    })
}

/// Premultiplied-free BGRA pixel for (x, y) in [0,1]^2.
fn sample(x: f32, y: f32, kind: Badge) -> [f32; 4] {
    if let Some(p) = badge(kind, x, y) {
        return p;
    }
    // Background tile: cobalt #2446C9, corner radius 22%.
    if !in_rrect(x, y, 0.0, 0.0, 1.0, 1.0, 0.22) {
        return [0.0; 4];
    }
    let bg = [0xC9 as f32, 0x46 as f32, 0x24 as f32, 255.0];
    let white = [0xFF as f32, 0xF7 as f32, 0xF5 as f32]; // BGR of #F5F7FF
                                                         // Glyph in a 24-unit grid, scaled into the middle 70% of the tile.
    let g = |v: f32| (v - 0.15) / 0.70 * 24.0;
    let (gx, gy) = (g(x), g(y));
    let strong = in_rrect(gx, gy, 2.5, 8.0, 10.5, 20.5, 2.0);
    let hole = (gx - 6.5).powi(2) + (gy - 17.6).powi(2) <= 0.9 * 0.9;
    let soft = in_rrect(gx, gy, 8.0, 4.0, 22.0, 14.5, 2.0);
    let mix = |a: f32, c: [f32; 3]| {
        [
            bg[0] + (c[0] - bg[0]) * a,
            bg[1] + (c[1] - bg[1]) * a,
            bg[2] + (c[2] - bg[2]) * a,
            255.0,
        ]
    };
    if strong && !hole {
        mix(1.0, white)
    } else if soft && !strong {
        mix(0.5, white)
    } else {
        bg
    }
}

fn render(size: u32, kind: Badge) -> Vec<u8> {
    const SS: u32 = 4;
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    // ICO bitmaps are stored bottom-up.
    for row in (0..size).rev() {
        for col in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (col as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                    let y = (row as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                    let s = sample(x, y, kind);
                    // accumulate premultiplied colour so edges blend correctly
                    let a = s[3] / 255.0;
                    acc[0] += s[0] * a;
                    acc[1] += s[1] * a;
                    acc[2] += s[2] * a;
                    acc[3] += s[3];
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            let un = |c: f32| if a > 0.0 { (c / n) / (a / 255.0) } else { 0.0 };
            px.extend_from_slice(&[
                un(acc[0]) as u8,
                un(acc[1]) as u8,
                un(acc[2]) as u8,
                a as u8,
            ]);
        }
    }
    px
}

fn ico(sizes: &[u32], kind: Badge) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let mut bmp = Vec::new();
            // BITMAPINFOHEADER; height is doubled (XOR + AND masks).
            bmp.extend_from_slice(&40u32.to_le_bytes());
            bmp.extend_from_slice(&(s as i32).to_le_bytes());
            bmp.extend_from_slice(&((s * 2) as i32).to_le_bytes());
            bmp.extend_from_slice(&1u16.to_le_bytes());
            bmp.extend_from_slice(&32u16.to_le_bytes());
            bmp.extend_from_slice(&[0u8; 24]);
            bmp.extend(render(s, kind));
            // AND mask: all zero (alpha channel is used), rows padded to 32 bits.
            let mask_row = s.div_ceil(32) * 4;
            bmp.extend(std::iter::repeat_n(0u8, (mask_row * s) as usize));
            bmp
        })
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, img) in sizes.iter().zip(&images) {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}

/// The VERSIONINFO block: Explorer's Properties > Details and Task Manager show "Relay" and the crate
/// version (REL-2). One language, US English, Unicode (040904B0).
fn version_info(version: &str) -> String {
    let mut n: Vec<u16> = version
        .split(['.', '-', '+'])
        .take(3)
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    n.resize(4, 0);
    let num = format!("{},{},{},{}", n[0], n[1], n[2], n[3]);
    format!(
        "1 VERSIONINFO\n\
         FILEVERSION {num}\n\
         PRODUCTVERSION {num}\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         BEGIN\n\
         BLOCK \"StringFileInfo\"\n\
         BEGIN\n\
         BLOCK \"040904B0\"\n\
         BEGIN\n\
         VALUE \"CompanyName\", \"Relay\"\n\
         VALUE \"FileDescription\", \"Relay\"\n\
         VALUE \"FileVersion\", \"{version}\"\n\
         VALUE \"InternalName\", \"Relay\"\n\
         VALUE \"OriginalFilename\", \"Relay.exe\"\n\
         VALUE \"ProductName\", \"Relay\"\n\
         VALUE \"ProductVersion\", \"{version}\"\n\
         END\n\
         END\n\
         BLOCK \"VarFileInfo\"\n\
         BEGIN\n\
         VALUE \"Translation\", 0x409, 1200\n\
         END\n\
         END\n"
    )
}

/// This version's part of the changelog, built into Settings' "What's new".
fn whats_new(changelog: &str, version: &str) -> String {
    let mut lines = changelog.lines();
    lines
        .find(|l| {
            l.strip_prefix("## ")
                .and_then(|h| h.split_whitespace().next())
                == Some(version)
        })
        .expect("docs/CHANGELOG.md has no section for this version");
    lines
        .take_while(|l| !l.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../docs/CHANGELOG.md");
    let changelog = fs::read_to_string("../../docs/CHANGELOG.md").unwrap();
    fs::write(
        PathBuf::from(env::var("OUT_DIR").unwrap()).join("whats_new.md"),
        whats_new(&changelog, &env::var("CARGO_PKG_VERSION").unwrap()),
    )
    .unwrap();
    // Release builds carry the camera DLL inside Relay.exe, so the elevated
    // installer never reads a file beside the exe (M1.8). Without
    // PB_CAMERA_DLL (development) it reads that file, from a safe folder only.
    println!("cargo::rustc-check-cfg=cfg(embedded_camera_dll)");
    println!("cargo:rerun-if-env-changed=PB_CAMERA_DLL");
    if let Some(dll) = env::var_os("PB_CAMERA_DLL") {
        let out = PathBuf::from(env::var("OUT_DIR").unwrap());
        fs::copy(&dll, out.join("pb_camera_source.dll"))
            .expect("PB_CAMERA_DLL must name the built pb_camera_source.dll");
        println!("cargo:rerun-if-changed={}", PathBuf::from(&dll).display());
        println!("cargo:rustc-cfg=embedded_camera_dll");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    // Resource 1 is the app icon; 2 to 5 are the tray's faces (`Face` in ui.rs).
    let mut script = String::new();
    for (id, name, kind) in [
        (1, "app", Badge::None),
        (2, "connected", Badge::None),
        (3, "not_connected", Badge::Cross),
        (4, "paused", Badge::Bars),
        (5, "sharing", Badge::Dot),
    ] {
        let path = out.join(format!("{name}.ico"));
        fs::write(&path, ico(&[16, 24, 32, 48, 64, 256], kind)).unwrap();
        let path = path.display().to_string().replace('\\', "\\\\");
        script.push_str(&format!("{id} ICON \"{path}\"\n"));
    }
    script.push_str(&version_info(&env::var("CARGO_PKG_VERSION").unwrap()));
    let rc = out.join("app.rc");
    fs::write(&rc, script).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
    // DLLs Relay.exe imports load from System32 only, never from its folder
    // (on top of SetDefaultDllDirectories at the start of main).
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
