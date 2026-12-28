//! Image regions (IPTC Photo Metadata's Image Region, stored in XMP as `Iptc4xmpExt:ImageRegion`;
//! <https://iptc.org/std/photometadata/specification/IPTC-PhotoMetadata#image-region>): an image's
//! main subject, the region whose role is `mainSubjectArea`
//! (<https://cv.iptc.org/newscodes/imageregionrole/>), read from an XMP sidecar (the `.xmp` file of
//! the same name beside the image, where tools that won't rewrite a file keep its metadata) or
//! from the XMP inside the image: JPEG's APP1 packet, PNG's `iTXt` chunk `XML:com.adobe.xmp`,
//! WebP's `XMP ` chunk. A rectangle, circle or polygon boundary, in relative or pixel units, is
//! read as the rectangle around it, in fractions of the image.

use craft_xml::{Canonical, El, Limits, Options};
use vectorcraft_doc::links::ImageRegion;

/// The namespaces read, each after the prefix the names below have for it: IPTC's extension schema and RDF.
const NAMESPACES: &[(&str, &str)] =
    &[("iptc", "http://iptc.org/std/Iptc4xmpExt/2008-02-29/"), ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#")];
/// The role a main subject's region has (its URI ends with it).
const MAIN_SUBJECT: &str = "mainSubjectArea";
/// What a packet is read within: real ones hold hundreds of nodes and are padded to a few kilobytes.
const LIMITS: Limits = Limits { max_input: 4 << 20, max_nodes: 100_000, max_attrs_total: 100_000, ..Limits::DEFAULT };
const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0"; // brand-ok: the XMP marker JPEG files use

/// Region `r` of an image's stored pixels as fractions of the image shown once `orientation` (its
/// EXIF orientation) turns or flips them: IPTC's regions are in the stored pixels, the orientation
/// not applied. `None` when it comes out flat.
pub fn oriented(r: ImageRegion, orientation: image::metadata::Orientation) -> Option<ImageRegion> {
    use image::metadata::Orientation as O;
    // Where a point of the stored pixels (fractions) shows.
    let at = |x: f64, y: f64| match orientation {
        O::NoTransforms => (x, y),
        O::Rotate90 => (1.0 - y, x),
        O::Rotate180 => (1.0 - x, 1.0 - y),
        O::Rotate270 => (y, 1.0 - x),
        O::FlipHorizontal => (1.0 - x, y),
        O::FlipVertical => (x, 1.0 - y),
        O::Rotate90FlipH => (y, x),
        O::Rotate270FlipH => (1.0 - y, 1.0 - x),
    };
    let (a, b) = (at(r.left, r.top), at(r.right, r.bottom));
    ImageRegion::checked(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

/// The main subject of an image `bytes` of `pixels` (width, height), from its sidecar `sidecar`
/// when it has one that names a main subject, else from its own XMP.
pub fn main_subject(bytes: &[u8], sidecar: Option<&[u8]>, pixels: (u32, u32)) -> Option<ImageRegion> {
    sidecar.and_then(|x| main_subject_in(x, pixels)).or_else(|| main_subject_in(&embedded_xmp(bytes)?, pixels))
}

/// The main subject an XMP packet names, as fractions of an image of `pixels` (for regions in
/// pixel units).
pub fn main_subject_in(xmp: &[u8], pixels: (u32, u32)) -> Option<ImageRegion> {
    let names = Canonical::new(NAMESPACES);
    let packet = Options::canonical(&names).strict().with_limits(LIMITS).parse(xmp).ok()?;
    let regions = packet.find_all("iptc:ImageRegion").flat_map(|r| r.children("rdf:Bag")).flat_map(|bag| bag.children("rdf:li"));
    regions.map(structure).filter(|region| role_is_main(region)).find_map(|region| boundary(region, pixels))
}

/// The element holding a structure's fields: `el` itself (`rdf:parseType="Resource"`, or fields as
/// its attributes), or the `rdf:Description` inside it.
fn structure(el: &El) -> &El {
    el.child("rdf:Description").unwrap_or(el)
}

/// Whether region `region` has the main subject's role: an identifier in its roles ending with it.
fn role_is_main(region: &El) -> bool {
    let main = |v: &str| v.trim().trim_end_matches('/').rsplit(['/', '#']).next() == Some(MAIN_SUBJECT);
    region.child("iptc:rRole").is_some_and(|roles| roles.descendants().any(|n| main(&n.text()) || n.attr("rdf:resource").is_some_and(main)))
}

/// The rectangle around region `region`'s boundary, in fractions of an image of `pixels`.
fn boundary(region: &El, pixels: (u32, u32)) -> Option<ImageRegion> {
    let b = structure(region.child("iptc:RegionBoundary")?);
    // A field is an attribute or a child element's text.
    let text = |s: &El, k: &str| s.attr(k).map(str::to_string).or_else(|| s.child_text(k).map(|v| v.trim().to_string()));
    let num = |s: &El, k: &str| text(s, k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    // Pixel units are fractions of the image's pixels; relative ones already are.
    let unit = text(b, "iptc:rbUnit");
    let (sx, sy) = match unit.as_deref().unwrap_or("relative") {
        "relative" => (1.0, 1.0),
        "pixel" if pixels.0 > 0 && pixels.1 > 0 => (pixels.0 as f64, pixels.1 as f64),
        _ => return None,
    };
    let (l, t, r, bo) = match text(b, "iptc:rbShape").as_deref().unwrap_or("rectangle") {
        "rectangle" => {
            let (x, y) = (num(b, "iptc:rbX")?, num(b, "iptc:rbY")?);
            (x, y, x + num(b, "iptc:rbW")?, y + num(b, "iptc:rbH")?)
        }
        // The radius is in the image's width units: pixels down as across, or, relative, the
        // width's fraction (the height's is that times the aspect ratio).
        "circle" => {
            let (x, y, rx) = (num(b, "iptc:rbX")?, num(b, "iptc:rbY")?, num(b, "iptc:rbRx")?);
            let ry = if unit.as_deref() == Some("pixel") || pixels.1 == 0 { rx } else { rx * pixels.0 as f64 / pixels.1 as f64 };
            (x - rx, y - ry, x + rx, y + ry)
        }
        "polygon" => {
            let vertices = structure(b.child("iptc:rbVertices")?);
            let points: Vec<(f64, f64)> =
                vertices.find_all("rdf:li").map(structure).filter_map(|p| Some((num(p, "iptc:rbX")?, num(p, "iptc:rbY")?))).collect();
            if points.len() < 3 {
                return None;
            }
            let fold = |f: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64, start: f64| points.iter().map(k).fold(start, f);
            (
                fold(f64::min, |p| p.0, f64::INFINITY),
                fold(f64::min, |p| p.1, f64::INFINITY),
                fold(f64::max, |p| p.0, f64::NEG_INFINITY),
                fold(f64::max, |p| p.1, f64::NEG_INFINITY),
            )
        }
        _ => return None,
    };
    ImageRegion::checked(l / sx, t / sy, r / sx, bo / sy)
}

/// The XMP packet inside image `bytes` (JPEG, PNG or WebP), if it has one.
pub fn embedded_xmp(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg_xmp(bytes)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_xmp(bytes)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp_xmp(bytes)
    } else {
        None
    }
}

fn jpeg_xmp(b: &[u8]) -> Option<Vec<u8>> {
    let mut at = 2usize;
    loop {
        let (&ff, &marker) = (b.get(at)?, b.get(at + 1)?);
        // Start of scan or end of image: no more metadata segments.
        if ff != 0xff || marker == 0xda || marker == 0xd9 {
            return None;
        }
        // Any marker may follow more than one 0xFF.
        if marker == 0xff {
            at += 1;
            continue;
        }
        // Markers that stand alone, with no length or data.
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            at += 2;
            continue;
        }
        let len = u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]) as usize;
        let data = b.get(at + 4..(at + 2).checked_add(len)?)?;
        if marker == 0xe1 && data.starts_with(JPEG_XMP) {
            return data.get(JPEG_XMP.len()..).map(<[u8]>::to_vec);
        }
        at = at.checked_add(2 + len)?;
    }
}

fn png_xmp(b: &[u8]) -> Option<Vec<u8>> {
    const KEY: &[u8] = b"XML:com.adobe.xmp\0"; // brand-ok: the iTXt keyword PNG files use
    let (_, data) = vectorcraft_doc::ppi::png_chunks(b).take_while(|(ty, _)| *ty != b"IEND").find(|(ty, d)| *ty == b"iTXt" && d.starts_with(KEY))?;
    // Compression flag and method, then the language tag and translated keyword, each ended by a
    // NUL; then the text. XMP's packet is stored uncompressed, so a compressed one is not read.
    let rest = data.get(KEY.len()..)?;
    if rest.first() != Some(&0) {
        return None;
    }
    let rest = rest.get(2..)?;
    let lang_end = rest.iter().position(|&c| c == 0)?;
    let rest = rest.get(lang_end + 1..)?;
    let translated_end = rest.iter().position(|&c| c == 0)?;
    rest.get(translated_end + 1..).map(<[u8]>::to_vec)
}

fn webp_xmp(b: &[u8]) -> Option<Vec<u8>> {
    let mut at = 12usize;
    while let Some(head) = b.get(at..at + 8) {
        let len = u32::from_le_bytes(head.get(4..8)?.try_into().ok()?) as usize;
        let data = b.get(at + 8..(at + 8).checked_add(len)?)?;
        if head.starts_with(b"XMP ") {
            return Some(data.to_vec());
        }
        // Chunks are padded to an even length.
        at = at.checked_add(8 + len + (len & 1))?;
    }
    None
}
