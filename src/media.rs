use gtk::{gdk, gdk_pixbuf::Pixbuf, glib, prelude::*};
use image::{ImageDecoder, ImageReader};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn video(p: &Path) -> bool {
    matches!(
        ext(p).as_str(),
        "mp4"
            | "mkv"
            | "mov"
            | "webm"
            | "avi"
            | "m4v"
            | "mpg"
            | "mpeg"
            | "ts"
            | "ogv"
            | "flv"
            | "wmv"
    )
}
pub fn supported(p: &Path) -> bool {
    video(p)
        || matches!(
            ext(p).as_str(),
            "jpg"
                | "jpeg"
                | "jfif"
                | "png"
                | "apng"
                | "gif"
                | "webp"
                | "svg"
                | "bmp"
                | "tif"
                | "tiff"
                | "ico"
                | "avif"
                | "heic"
                | "heif"
        )
}
pub fn scan(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            !e.file_name().as_encoded_bytes().starts_with(b".")
                && supported(&e.path())
                && e.file_type().is_ok_and(|t| t.is_file())
        })
        .map(|e| e.path())
        .collect();
    files.sort_by_cached_key(|p| {
        glib::FilenameCollationKey::from(p.file_name().unwrap().to_string_lossy())
    });
    files
}

pub struct Pixels {
    pub original: (i32, i32),
    pub w: i32,
    pub h: i32,
    stride: usize,
    alpha: bool,
    pub bytes: glib::Bytes,
    pub animated: bool,
}
impl Pixels {
    pub fn rgba(w: u32, h: u32, bytes: Vec<u8>) -> Self {
        Self {
            original: (w as i32, h as i32),
            w: w as i32,
            h: h as i32,
            stride: w as usize * 4,
            alpha: true,
            bytes: glib::Bytes::from_owned(bytes),
            animated: false,
        }
    }
    pub fn texture(&self) -> gdk::Texture {
        let format = if self.alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(self.w, self.h, format, &self.bytes, self.stride).upcast()
    }
    pub fn crop(&self, r: gdk::Rectangle) -> gdk::Texture {
        let channels = if self.alpha { 4 } else { 3 };
        let offset = r.x() as usize * channels;
        let stride = r.width() as usize * channels;
        let mut buf = Vec::with_capacity(stride * r.height() as usize);
        for y in r.y()..r.y() + r.height() {
            let start = self.stride * y as usize + offset;
            buf.extend_from_slice(&self.bytes[start..start + stride]);
        }
        let format = if self.alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(
            r.width(),
            r.height(),
            format,
            &glib::Bytes::from_owned(buf),
            stride,
        )
        .upcast()
    }
    fn pixbuf(buf: Pixbuf, mut original: (i32, i32)) -> Self {
        let orientation = buf
            .option("orientation")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(1);
        if orientation >= 5 {
            original = (original.1, original.0);
        }
        let buf = if orientation > 1 {
            buf.apply_embedded_orientation().unwrap_or(buf)
        } else {
            buf
        };
        Self {
            original,
            w: buf.width(),
            h: buf.height(),
            stride: buf.rowstride() as usize,
            alpha: buf.has_alpha(),
            bytes: buf.read_pixel_bytes(),
            animated: false,
        }
    }
}

pub type Bounds = (i32, i32);
pub const FULL: Bounds = (i32::MAX, i32::MAX);
// GdkPixbuf's JPEG loader passes the requested scale down to libjpeg-turbo.
// Keep natural dimensions separate so a detail upgrade never moves the viewport.
pub fn decode(p: &Path, bounds: Bounds) -> Result<Pixels, String> {
    let kind = ext(p);
    // Full JPEGs can transfer the Rust decoder's owned RGB buffer directly
    // to GTK, avoiding the extra full-size copy from a mutable Pixbuf.
    if (bounds != FULL && matches!(kind.as_str(), "jpg" | "jpeg" | "jfif"))
        || matches!(kind.as_str(), "svg" | "avif" | "heif" | "heic")
    {
        let (_, w, h) = Pixbuf::file_info(p).ok_or("无法读取图片尺寸")?;
        let b = if kind == "svg" && bounds == FULL {
            (w, h)
        } else {
            bounds
        };
        let buf = if kind != "svg" && w <= b.0 && h <= b.1 {
            Pixbuf::from_file(p)
        } else {
            Pixbuf::from_file_at_scale(p, b.0, b.1, true)
        };
        return buf
            .map(|b| Pixels::pixbuf(b, (w, h)))
            .map_err(|e| e.to_string());
    }
    let mut decoder = ImageReader::open(p)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)
        .or_else(|err| {
            if kind == "ico" {
                embedded_icon(p).ok_or(err)
            } else {
                Err(err)
            }
        })
        .map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    let (w, h) = (img.width(), img.height());
    let mut out = match img {
        image::DynamicImage::ImageRgb8(rgb) => Pixels {
            original: (w as i32, h as i32),
            w: w as i32,
            h: h as i32,
            stride: w as usize * 3,
            alpha: false,
            bytes: glib::Bytes::from_owned(rgb.into_raw()),
            animated: false,
        },
        other => Pixels::rgba(w, h, other.into_rgba8().into_raw()),
    };
    out.animated = match kind.as_str() {
        "gif" | "apng" => true,
        "png" | "webp" => is_animation(p, &kind),
        _ => false,
    };
    Ok(out)
}
// Some ICO writers embed RGB rather than RGBA PNGs. The ICO decoder rejects
// those, even though the largest embedded PNG is independently readable.
fn embedded_icon(p: &Path) -> Option<image::DynamicImage> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(p).ok()?;
    let mut head = [0; 6];
    file.read_exact(&mut head).ok()?;
    if head[..4] != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes([head[4], head[5]]) as usize;
    let mut table = vec![0; count * 16];
    file.read_exact(&mut table).ok()?;
    let size = |n: u8| if n == 0 { 256 } else { n as u32 };
    let entry = table
        .chunks_exact(16)
        .max_by_key(|e| size(e[0]) * size(e[1]))?;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?);
    let off = u32::from_le_bytes(entry[12..16].try_into().ok()?);
    file.seek(SeekFrom::Start(off.into())).ok()?;
    let mut png = vec![];
    file.take(u64::from(len.min(4 * 1024 * 1024)))
        .read_to_end(&mut png)
        .ok()?;
    image::load_from_memory_with_format(&png, image::ImageFormat::Png).ok()
}
fn is_animation(p: &Path, kind: &str) -> bool {
    let Ok(f) = fs::File::open(p) else {
        return false;
    };
    let r = std::io::BufReader::new(f);
    if kind == "png" {
        image::codecs::png::PngDecoder::new(r)
            .and_then(|d| d.is_apng())
            .unwrap_or(false)
    } else {
        image::codecs::webp::WebPDecoder::new(r).is_ok_and(|d| d.has_animation())
    }
}

// hfile uses a fixed 320px hash seed. Larger grid cells add a size suffix
// in 320px steps; never enumerate the user's entire thumbnail directory.
const THUMB_STEP: u32 = 320;
const MAX_TIER: u32 = 12; // 3840px, including a full-width 4K grid

pub fn hfile_thumb(p: &Path, bounds: Bounds) -> Option<Pixels> {
    let edge = bounds.0.max(bounds.1).max(1) as u32;
    read_thumb(p, Some(edge)).map(|(pixels, _)| pixels)
}
fn read_thumb(p: &Path, edge: Option<u32>) -> Option<(Pixels, u32)> {
    use std::os::unix::fs::MetadataExt;
    let dir = std::env::var_os("HFILE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".hfile"));
    let m = p.metadata().ok()?;
    let mut key = blake3::Hasher::new();
    key.update(p.as_os_str().as_encoded_bytes())
        .update(&m.len().to_le_bytes())
        .update(&m.mtime().to_le_bytes())
        .update(&(m.mtime_nsec() as u32).to_le_bytes())
        .update(&THUMB_STEP.to_le_bytes());
    let hash = key.finalize().to_hex();
    cached_thumb(&dir.join("cache/thumb"), &hash[..24], edge)
}

fn cached_thumb(root: &Path, key: &str, edge: Option<u32>) -> Option<(Pixels, u32)> {
    // Prefer a fit-sized placeholder, then smaller tiers before oversized ones.
    // Filmstrip entries stay small: its cache can hold 64 textures at once.
    let limit = if edge.is_some() { MAX_TIER } else { 1 };
    let target = edge
        .unwrap_or(THUMB_STEP)
        .div_ceil(THUMB_STEP)
        .clamp(1, limit);
    (1..=target)
        .rev()
        .chain(target + 1..=limit)
        .find_map(|tier| {
            let max_edge = tier * THUMB_STEP;
            let name = if tier == 1 {
                format!("{key}.hth")
            } else {
                format!("{key}-{max_edge}.hth")
            };
            let b = fs::read(root.join(name)).ok()?;
            decode_thumb(&b, max_edge)
        })
}
fn decode_thumb(b: &[u8], max_edge: u32) -> Option<(Pixels, u32)> {
    if b.get(..4)? != b"HTH1" {
        return None;
    }
    let payload = b.get(12..)?;
    let hdr = qoi::decode_header(payload).ok()?;
    let w = u16::from_le_bytes([b[4], b[5]]) as u32;
    let h = u16::from_le_bytes([b[6], b[7]]) as u32;
    let duration = u32::from_le_bytes(b[8..12].try_into().ok()?);
    if (hdr.width, hdr.height) != (w, h)
        || u32::from(w) > max_edge
        || u32::from(h) > max_edge
        || hdr.channels != qoi::Channels::Rgba
    {
        return None;
    }
    let (_, data) = qoi::decode_to_vec(payload).ok()?;
    Some((Pixels::rgba(w, h, data), duration))
}

pub fn poster(p: &Path, edge: u32, seconds: f64) -> Option<Pixels> {
    let out = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-threads",
            "2",
            "-ss",
            &seconds.to_string(),
            "-i",
        ])
        .arg(p)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            &format!(
                "scale={edge}:{edge}:force_original_aspect_ratio=decrease:flags=fast_bilinear"
            ),
            "-c:v",
            "bmp",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let img = image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Bmp)
        .ok()?
        .into_rgba8();
    Some(Pixels::rgba(img.width(), img.height(), img.into_raw()))
}
pub fn thumbnail(p: &Path) -> Option<(Pixels, u32)> {
    if let Some(hit) = read_thumb(p, None) {
        return Some(hit);
    }
    if video(p) {
        let pic = poster(p, 240, 0.)?;
        let seconds = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(p)
            .output()
            .ok()
            .and_then(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .parse::<f64>()
                    .ok()
            })
            .unwrap_or(0.);
        return Some((pic, (seconds * 1000.) as u32));
    }
    let b = Pixbuf::from_file_at_scale(p, 240, 150, true).ok()?;
    Some((Pixels::pixbuf(b, (0, 0)), 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnail_header_and_duration() {
        let mut b = b"HTH1\x02\x00\x01\x00\xd2\x04\x00\x00".to_vec();
        b.extend(qoi::encode_to_vec([0, 0, 255, 255, 0, 0, 0, 0], 2, 1).unwrap());
        let (img, time) = decode_thumb(&b, THUMB_STEP).unwrap();
        assert_eq!((img.w, img.h, time), (2, 1, 1234));
        b[4] = 3;
        assert!(decode_thumb(&b, THUMB_STEP).is_none());
        assert!(decode_thumb(&b[..9], THUMB_STEP).is_none());
    }
    #[test]
    fn grid_cache_tiers_and_fallback() {
        let dir = std::env::temp_dir().join(format!("hview-thumb-{}", glib::uuid_string_random()));
        fs::create_dir(&dir).unwrap();
        let write = |name: &str, w: u16| {
            let mut b = b"HTH1".to_vec();
            b.extend(w.to_le_bytes());
            b.extend([1, 0, 0, 0, 0, 0]);
            b.extend(qoi::encode_to_vec(vec![0; w as usize * 4], w.into(), 1).unwrap());
            fs::write(dir.join(name), b).unwrap();
        };
        let width = |target| cached_thumb(&dir, "k", target).map(|(pic, _)| pic.w);
        write("k-3840.hth", 3840);
        assert_eq!(width(Some(1000)), Some(3840));
        assert_eq!(width(None), None);
        write("k.hth", 320);
        write("k-640.hth", 640);
        write("k-1280.hth", 1280);
        assert_eq!(width(None), Some(320));
        assert_eq!(width(Some(600)), Some(640));
        assert_eq!(width(Some(1200)), Some(1280));
        fs::write(dir.join("k-1280.hth"), b"corrupt").unwrap();
        write("k-640.hth", 641);
        assert_eq!(width(Some(1200)), Some(320));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn directory_order_and_filter() {
        let tmp = std::env::temp_dir().join(format!("hview-test-{}", glib::uuid_string_random()));
        fs::create_dir(&tmp).unwrap();
        for name in ["1.jpg", "10.png", "2.MP4", ".hidden.png", "readme.txt"] {
            fs::write(tmp.join(name), []).unwrap();
        }
        let photos = scan(&tmp);
        fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(
            photos,
            [tmp.join("1.jpg"), tmp.join("2.MP4"), tmp.join("10.png")]
        );
    }
}
