//! Renders the app icon from `assets/icon.svg` (and the padded `assets/icon-macos.svg` for the
//! macOS bundle) into `assets/icon.png`, `assets/icon.ico` and `assets/icon.icns`.
//!
//! The SVGs come from the desktop logo family's `build.py` (`build("rdpilot")` and
//! `build("rdpilot", macos_padded=True)`). Run `cargo run --example icon` after changing them.

use std::path::Path;

use resvg::{tiny_skia, usvg};

fn tree(svg: &str) -> usvg::Tree {
    usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .expect("a valid icon SVG")
}

/// The icon at `size` pixels as a PNG.
fn png(tree: &usvg::Tree, size: u32) -> Vec<u8> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("a non-empty size");
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgba))
        .expect("encoding a PNG in memory");
    out
}

/// An ICO file with PNG-compressed images.
fn ico(tree: &usvg::Tree, sizes: &[u32]) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&size| (size, png(tree, size))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    out
}

/// An ICNS file with PNG images, including the Retina variants.
fn icns(tree: &usvg::Tree) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, size) in [
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
        (b"ic11", 32),
        (b"ic12", 64),
        (b"ic13", 256),
        (b"ic14", 512),
    ] {
        let data = png(tree, size);
        body.extend_from_slice(kind);
        body.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(&data);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn main() -> std::io::Result<()> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let icon = tree(&std::fs::read_to_string(assets.join("icon.svg"))?);
    let macos = tree(&std::fs::read_to_string(assets.join("icon-macos.svg"))?);
    std::fs::write(assets.join("icon.png"), png(&icon, 512))?;
    std::fs::write(
        assets.join("icon.ico"),
        ico(&icon, &[16, 20, 24, 32, 40, 48, 64, 128, 256]),
    )?;
    std::fs::write(assets.join("icon.icns"), icns(&macos))?;
    println!(
        "wrote icon.png, icon.ico and icon.icns to {}",
        assets.display()
    );
    Ok(())
}
