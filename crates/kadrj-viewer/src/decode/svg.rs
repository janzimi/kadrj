//! `SVG` and gzip-compressed `SVGZ` loader (`resvg` / `usvg`) with crisp zoom re-rendering.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use flate2::read::GzDecoder;
use kadrj_resizer::fs_ops::to_fs_path;
use resvg::{tiny_skia, usvg};

use super::{DecodeError, RgbaFrame};

const MAX_SVG_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_SVG_MAX_RENDER_SIDE: u32 = 4096;
const INITIAL_SVG_MAX_SIDE: u32 = 2048;

static SYSTEM_FONTDB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

fn read_svg_bytes(path: &Path) -> Result<Vec<u8>, DecodeError> {
    let file = File::open(to_fs_path(path))
        .map_err(|err| DecodeError::new(format!("SVG open failed: {err}")))?;

    let mut raw = Vec::new();
    file.take(MAX_SVG_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|err| DecodeError::new(format!("SVG read failed: {err}")))?;
    if raw.len() as u64 > MAX_SVG_BYTES {
        return Err(DecodeError::new("SVG file exceeds 32 MiB safety limit"));
    }

    let is_gzip = raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B;
    if !is_gzip {
        return Ok(raw);
    }

    let mut decoded = Vec::new();
    GzDecoder::new(raw.as_slice())
        .take(MAX_SVG_BYTES + 1)
        .read_to_end(&mut decoded)
        .map_err(|err| DecodeError::new(format!("SVGZ gzip decode failed: {err}")))?;
    if decoded.len() as u64 > MAX_SVG_BYTES {
        return Err(DecodeError::new(
            "decompressed SVGZ exceeds 32 MiB safety limit",
        ));
    }
    Ok(decoded)
}

fn parse_tree(path: &Path) -> Result<usvg::Tree, DecodeError> {
    let bytes = read_svg_bytes(path)?;
    let options = usvg::Options {
        fontdb: Arc::clone(&SYSTEM_FONTDB),
        ..usvg::Options::default()
    };
    usvg::Tree::from_data(&bytes, &options)
        .map_err(|err| DecodeError::new(format!("SVG parse failed: {err}")))
}

fn tree_logical_size(tree: &usvg::Tree) -> (f32, f32) {
    let size = tree.size();
    (size.width().max(1.0), size.height().max(1.0))
}

fn pixmap_to_rgba(pixmap: &tiny_skia::Pixmap) -> Result<RgbaFrame, DecodeError> {
    let width = pixmap.width();
    let height = pixmap.height();
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for premul in pixmap.pixels() {
        let straight = premul.demultiply();
        pixels.extend_from_slice(&[
            straight.red(),
            straight.green(),
            straight.blue(),
            straight.alpha(),
        ]);
    }
    RgbaFrame::new(width, height, pixels)
}

fn render_tree_at_scale(
    tree: &usvg::Tree,
    scale: f32,
    max_side: u32,
) -> Result<RgbaFrame, DecodeError> {
    let (src_w, src_h) = tree_logical_size(tree);
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let cap = max_side.clamp(1, 8192) as f32;
    let raw_w = src_w * safe_scale;
    let raw_h = src_h * safe_scale;
    let downscale = (cap / raw_w).min(cap / raw_h).min(1.0);
    let eff_scale = safe_scale * downscale;

    let target_w = ((src_w * eff_scale).round() as u32).max(1);
    let target_h = ((src_h * eff_scale).round() as u32).max(1);

    let mut pixmap = tiny_skia::Pixmap::new(target_w, target_h)
        .ok_or_else(|| DecodeError::new("failed to allocate SVG pixmap"))?;

    let transform =
        tiny_skia::Transform::from_scale(target_w as f32 / src_w, target_h as f32 / src_h);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    pixmap_to_rgba(&pixmap)
}

pub(crate) fn render_svg_xml_rgba(xml: &str, max_side: u32) -> Result<RgbaFrame, DecodeError> {
    let options = usvg::Options {
        fontdb: Arc::clone(&SYSTEM_FONTDB),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(xml.as_bytes(), &options)
        .map_err(|err| DecodeError::new(format!("SVG stamp parse failed: {err}")))?;
    render_tree_at_scale(&tree, 1.0, max_side)
}

fn render_tree_region(
    tree: &usvg::Tree,
    region_uv: [f32; 4],
    out_width: u32,
    out_height: u32,
) -> Result<RgbaFrame, DecodeError> {
    let (src_w, src_h) = tree_logical_size(tree);
    let u0 = region_uv[0].clamp(0.0, 1.0);
    let v0 = region_uv[1].clamp(0.0, 1.0);
    let u1 = region_uv[2].clamp(u0, 1.0);
    let v1 = region_uv[3].clamp(v0, 1.0);
    let span_u = (u1 - u0).max(1e-5);
    let span_v = (v1 - v0).max(1e-5);

    let target_w = out_width.clamp(1, DEFAULT_SVG_MAX_RENDER_SIDE);
    let target_h = out_height.clamp(1, DEFAULT_SVG_MAX_RENDER_SIDE);
    let mut pixmap = tiny_skia::Pixmap::new(target_w, target_h)
        .ok_or_else(|| DecodeError::new("failed to allocate SVG region pixmap"))?;

    let scale_x = target_w as f32 / (span_u * src_w);
    let scale_y = target_h as f32 / (span_v * src_h);
    let tx = -(u0 * src_w) * scale_x;
    let ty = -(v0 * src_h) * scale_y;
    let transform = tiny_skia::Transform::from_scale(scale_x, scale_y).post_translate(tx, ty);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    pixmap_to_rgba(&pixmap)
}

#[derive(Clone)]
pub struct VectorDocument {
    tree: Arc<usvg::Tree>,
    logical_width: u32,
    logical_height: u32,
    initial_frame: RgbaFrame,
}

impl fmt::Debug for VectorDocument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VectorDocument")
            .field("logical_width", &self.logical_width)
            .field("logical_height", &self.logical_height)
            .field(
                "initial_frame",
                &(self.initial_frame.width, self.initial_frame.height),
            )
            .finish_non_exhaustive()
    }
}

impl VectorDocument {
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let tree = parse_tree(path)?;
        let (width_f, height_f) = tree_logical_size(&tree);
        let logical_width = (width_f.round() as u32).max(1);
        let logical_height = (height_f.round() as u32).max(1);
        let initial_frame = render_tree_at_scale(&tree, 1.0, INITIAL_SVG_MAX_SIDE)?;

        Ok(Self {
            tree: Arc::new(tree),
            logical_width,
            logical_height,
            initial_frame,
        })
    }

    #[must_use]
    pub const fn logical_dimensions(&self) -> (u32, u32) {
        (self.logical_width, self.logical_height)
    }

    #[must_use]
    pub const fn initial_frame(&self) -> &RgbaFrame {
        &self.initial_frame
    }

    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.initial_frame.estimated_bytes()
    }

    pub fn render_at_scale(&self, scale: f32, max_side: u32) -> Result<RgbaFrame, DecodeError> {
        render_tree_at_scale(&self.tree, scale, max_side)
    }

    pub fn render_region(
        &self,
        region_uv: [f32; 4],
        out_width: u32,
        out_height: u32,
    ) -> Result<RgbaFrame, DecodeError> {
        render_tree_region(&self.tree, region_uv, out_width, out_height)
    }
}

pub fn probe_svg_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    let tree = parse_tree(path)?;
    let (width_f, height_f) = tree_logical_size(&tree);
    Ok((
        (width_f.round() as u32).max(1),
        (height_f.round() as u32).max(1),
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::{DEFAULT_SVG_MAX_RENDER_SIDE, VectorDocument, probe_svg_dimensions};

    static SVG_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = SVG_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_svg_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn opens_svg_and_svgz_and_rerenders_crisply_at_zoom() {
        let dir = TempDir::new("svg_zoom");
        let svg_xml = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">
            <rect x="0" y="0" width="40" height="40" fill="#ff0000"/>
        </svg>"##;

        let svg_path = dir.path.join("sample.svg");
        fs::write(&svg_path, svg_xml).unwrap();

        let svgz_path = dir.path.join("sample.svgz");
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(svg_xml).unwrap();
        fs::write(&svgz_path, gz.finish().unwrap()).unwrap();

        assert_eq!(probe_svg_dimensions(&svg_path).unwrap(), (80, 40));
        assert_eq!(probe_svg_dimensions(&svgz_path).unwrap(), (80, 40));

        let doc = VectorDocument::open(&svgz_path).unwrap();
        assert_eq!(doc.logical_dimensions(), (80, 40));
        assert_eq!(
            (doc.initial_frame().width, doc.initial_frame().height),
            (80, 40)
        );

        let zoomed = doc
            .render_at_scale(2.5, DEFAULT_SVG_MAX_RENDER_SIDE)
            .unwrap();
        assert_eq!((zoomed.width, zoomed.height), (200, 100));
        // Left half is opaque red, right half is fully transparent.
        assert_eq!(&zoomed.pixels[0..4], &[255, 0, 0, 255]);
        let right_idx = 150 * 4;
        assert_eq!(&zoomed.pixels[right_idx..right_idx + 4], &[0, 0, 0, 0]);

        // Rendering only the left half at high resolution fills the output with opaque red.
        let crop = doc.render_region([0.0, 0.0, 0.5, 1.0], 160, 160).unwrap();
        assert_eq!((crop.width, crop.height), (160, 160));
        assert_eq!(&crop.pixels[0..4], &[255, 0, 0, 255]);
    }
}
