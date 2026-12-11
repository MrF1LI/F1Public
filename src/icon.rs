use anyhow::{Context, Result, bail, ensure};
use image::{Rgba, RgbaImage};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn attr<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name)
        .map(|a| a.value())
}
fn files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten().take(2000) {
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && let Ok(entries) = fs::read_dir(entry.path())
            {
                out.extend(entries.flatten().take(10000).map(|e| e.path()));
            }
        }
    }
    out.sort();
    out
}
fn resource(reference: &str, paths: &[PathBuf]) -> Option<PathBuf> {
    let name = reference.rsplit('/').next()?.split('.').next()?;
    let kind = reference
        .trim_start_matches('@')
        .split('/')
        .next()
        .unwrap_or("");
    let mut matches: Vec<_> = paths
        .iter()
        .filter(|p| {
            p.file_stem().is_some_and(|s| s == name)
                && (reference.starts_with("res/")
                    || p.parent()
                        .and_then(|p| p.file_name())
                        .is_some_and(|dir| dir.to_string_lossy().starts_with(kind)))
        })
        .collect();
    matches.sort_by_key(|p| {
        let dir = p
            .parent()
            .unwrap()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        if dir.contains("anydpi") {
            0
        } else if dir.contains("xxxhdpi") {
            1
        } else if dir.contains("xxhdpi") {
            2
        } else if dir.contains("xhdpi") {
            3
        } else {
            4
        }
    });
    matches.first().map(|p| (*p).clone())
}
fn text(path: &Path) -> Result<String> {
    ensure!(
        fs::metadata(path)?.len() < 2 * 1024 * 1024,
        "Icon XML too large"
    );
    Ok(fs::read_to_string(path)?)
}
fn color(value: &str, paths: &[PathBuf], depth: usize) -> Option<String> {
    if depth > 8 {
        return None;
    }
    match value {
        "@android:color/white" => return Some("#ffffff".into()),
        "@android:color/black" => return Some("#000000".into()),
        "@android:color/transparent" => return Some("none".into()),
        _ => {}
    }
    if let Some(name) = value.strip_prefix("@color/") {
        for path in paths.iter().filter(|p| {
            p.parent()
                .and_then(|p| p.file_name())
                .is_some_and(|n| n == "values")
                && p.extension().is_some_and(|s| s == "xml")
        }) {
            if let Ok(xml) = text(path)
                && let Ok(doc) = roxmltree::Document::parse(&xml)
            {
                for n in doc
                    .descendants()
                    .filter(|n| n.has_tag_name("color") && n.attribute("name") == Some(name))
                {
                    if let Some(value) = n.text() {
                        return color(value.trim(), paths, depth + 1);
                    }
                }
            }
        }
        return None;
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        if hex.len() == 8 {
            let v = u32::from_str_radix(hex, 16).ok()?;
            return Some(format!(
                "rgba({},{},{},{})",
                (v >> 16) & 255,
                (v >> 8) & 255,
                v & 255,
                ((v >> 24) & 255) as f32 / 255.
            ));
        }
        if hex.len() == 6 || hex.len() == 3 {
            return Some(value.to_owned());
        }
    }
    None
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}
fn vector_node(n: roxmltree::Node<'_, '_>, paths: &[PathBuf], depth: usize) -> String {
    if depth > 64 {
        return String::new();
    }
    match n.tag_name().name() {
        "path" => {
            let data = escape(attr(n, "pathData").unwrap_or(""));
            let fill = color(attr(n, "fillColor").unwrap_or("#00000000"), paths, 0)
                .unwrap_or_else(|| "none".into());
            let stroke = color(attr(n, "strokeColor").unwrap_or("#00000000"), paths, 0)
                .unwrap_or_else(|| "none".into());
            let number = |name| {
                attr(n, name)
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(if name == "strokeWidth" { 0. } else { 1. })
            };
            format!(
                "<path d=\"{data}\" fill=\"{fill}\" fill-opacity=\"{}\" stroke=\"{stroke}\" stroke-opacity=\"{}\" stroke-width=\"{}\" fill-rule=\"{}\"/>",
                number("fillAlpha"),
                number("strokeAlpha"),
                number("strokeWidth"),
                if attr(n, "fillType") == Some("evenOdd") {
                    "evenodd"
                } else {
                    "nonzero"
                }
            )
        }
        "group" => {
            let number = |name, default| {
                attr(n, name)
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(default)
            };
            let px = number("pivotX", 0.);
            let py = number("pivotY", 0.);
            let contents = n
                .children()
                .filter(|n| n.is_element())
                .map(|n| vector_node(n, paths, depth + 1))
                .collect::<String>();
            format!(
                "<g transform=\"translate({} {}) rotate({} {} {}) translate({px} {py}) scale({} {}) translate({} {})\">{contents}</g>",
                number("translateX", 0.),
                number("translateY", 0.),
                number("rotation", 0.),
                px,
                py,
                number("scaleX", 1.),
                number("scaleY", 1.),
                -px,
                -py
            )
        }
        _ => String::new(),
    }
}
fn svg_image(svg: &str) -> Result<RgbaImage> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(256, 256).context("Cannot allocate icon")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(
            256. / tree.size().width(),
            256. / tree.size().height(),
        ),
        &mut pixmap.as_mut(),
    );
    let mut bytes = pixmap.take();
    for p in bytes.chunks_exact_mut(4) {
        if p[3] > 0 {
            let a = p[3] as u32;
            for v in &mut p[..3] {
                *v = ((*v as u32 * 255) / a).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(256, 256, bytes).context("Invalid icon pixels")
}
fn decode(path: &Path, paths: &[PathBuf], depth: usize) -> Result<RgbaImage> {
    ensure!(depth < 12, "Recursive icon resource");
    if path.extension().is_none_or(|s| s != "xml") {
        ensure!(
            fs::metadata(path)?.len() <= 8 * 1024 * 1024,
            "Icon too large"
        );
        let dimensions = image::ImageReader::open(path)?
            .with_guessed_format()?
            .into_dimensions()?;
        ensure!(
            dimensions.0 <= 4096 && dimensions.1 <= 4096,
            "Icon dimensions too large"
        );
        return Ok(image::open(path)?.to_rgba8());
    }
    let xml = text(path)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let root = doc.root_element();
    if root.has_tag_name("vector") {
        let w = attr(root, "viewportWidth")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(108.);
        let h = attr(root, "viewportHeight")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(108.);
        let body = root
            .children()
            .filter(|n| n.is_element())
            .map(|n| vector_node(n, paths, 0))
            .collect::<String>();
        return svg_image(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" viewBox=\"0 0 {w} {h}\">{body}</svg>"
        ));
    }
    if root.has_tag_name("adaptive-icon") {
        let mut output = RgbaImage::from_pixel(256, 256, Rgba([0, 0, 0, 0]));
        for layer in root
            .children()
            .filter(|n| n.has_tag_name("background") || n.has_tag_name("foreground"))
        {
            let rendered = if let Some(value) = attr(layer, "drawable") {
                if let Some(color) = color(value, paths, 0) {
                    svg_image(&format!(
                        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><rect width=\"64\" height=\"64\" fill=\"{color}\"/></svg>"
                    ))?
                } else {
                    decode(
                        &resource(value, paths).context("Missing adaptive icon layer")?,
                        paths,
                        depth + 1,
                    )?
                }
            } else {
                bail!("Unsupported inline adaptive icon layer");
            };
            // Resource densities differ; composite layers in the same logical icon bounds.
            let rendered = image::DynamicImage::ImageRgba8(rendered)
                .resize(256, 256, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let x = (256 - rendered.width()) / 2;
            let y = (256 - rendered.height()) / 2;
            image::imageops::overlay(&mut output, &rendered, i64::from(x), i64::from(y));
        }
        return Ok(output);
    }
    bail!("Unsupported Android icon drawable")
}
pub fn load(base: &Path, fallback: Option<&str>) -> Result<RgbaImage> {
    let resources = base.join("Decompiler/resources");
    let paths = files(&resources.join("res"));
    let manifest = text(&resources.join("AndroidManifest.xml")).ok();
    let reference = manifest.as_deref().and_then(|xml| {
        roxmltree::Document::parse(xml).ok().and_then(|doc| {
            doc.descendants()
                .find(|n| n.has_tag_name("application"))
                .and_then(|n| attr(n, "icon").map(str::to_owned))
        })
    });
    if let Some(reference) = reference
        && let Some(path) = resource(&reference, &paths)
        && let Ok(image) = decode(&path, &paths, 0)
    {
        return Ok(image);
    }
    if let Some(reference) = fallback {
        if let Some(path) = resource(reference, &paths)
            && let Ok(image) = decode(&path, &paths, 0)
        {
            return Ok(image);
        }
        let path = base.join(reference);
        if path.starts_with(base)
            && let Ok(image) = decode(&path, &paths, 0)
        {
            return Ok(image);
        }
    }
    bail!("Application icon unavailable")
}
/// Bundled logo from Android OffSec; decoded once, independently of the current APK.
pub fn file_logo() -> Result<RgbaImage> {
    // The supplied SVG embeds this PNG; use its original pixels without a second rasterization.
    Ok(image::load_from_memory(include_bytes!("../assets/redteam_logo.png"))?.to_rgba8())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_file_logo_decodes() {
        let icon = file_logo().unwrap();
        assert_eq!(icon.dimensions(), (345, 221));
        assert!(icon.pixels().any(|p| p[3] > 0));
    }
    #[test]
    fn adaptive_bitmap_layers_fit_all_corners_at_different_densities() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Decompiler/resources");
        fs::create_dir_all(root.join("res/mipmap-anydpi-v26")).unwrap();
        fs::create_dir_all(root.join("res/drawable")).unwrap();
        fs::write(root.join("AndroidManifest.xml"), r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/icon"/></manifest>"#).unwrap();
        fs::write(root.join("res/mipmap-anydpi-v26/icon.xml"), r##"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="#ffffff"/><foreground android:drawable="@drawable/layer"/></adaptive-icon>"##).unwrap();
        let colors = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 0, 255],
        ];
        for size in [108, 432, 512] {
            RgbaImage::from_fn(size, size, |x, y| {
                Rgba(colors[usize::from(x >= size / 2) + 2 * usize::from(y >= size / 2)])
            })
            .save(root.join("res/drawable/layer.png"))
            .unwrap();
            let icon = load(tmp.path(), None).unwrap();
            assert_eq!(icon.dimensions(), (256, 256));
            for (i, (x, y)) in [(8, 8), (247, 8), (8, 247), (247, 247)]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    icon.get_pixel(x, y).0,
                    colors[i],
                    "{size} pixel layer corner {i}"
                );
            }
        }
    }
    #[test]
    fn renders_decompiled_adaptive_vector_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Decompiler/resources");
        fs::create_dir_all(root.join("res/mipmap-anydpi-v26")).unwrap();
        fs::create_dir_all(root.join("res/drawable")).unwrap();
        fs::write(root.join("AndroidManifest.xml"),r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application android:icon="@mipmap/ic_launcher"/></manifest>"#).unwrap();
        fs::write(root.join("res/mipmap-anydpi-v26/ic_launcher.xml"),r##"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="#ff0000"/><foreground android:drawable="@drawable/foreground"/></adaptive-icon>"##).unwrap();
        fs::write(root.join("res/drawable/foreground.xml"),r##"<vector xmlns:android="http://schemas.android.com/apk/res/android" android:viewportWidth="64" android:viewportHeight="64"><path android:fillColor="#00ff00" android:pathData="M16,16 H48 V48 H16 Z"/></vector>"##).unwrap();
        let image = load(tmp.path(), None).unwrap();
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(
            image.get_pixel(image.width() / 2, image.height() / 2).0,
            [0, 255, 0, 255]
        );
    }
}
