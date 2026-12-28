//! The main subject an image or its XMP sidecar names.

use vectorcraft_doc::links::ImageRegion;

use vectorcraft_engine::cmd::fileio::regions::{embedded_xmp, main_subject, main_subject_in};

const IPTC_EXT: &str = "http://iptc.org/std/Iptc4xmpExt/2008-02-29/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0"; // brand-ok: the XMP marker JPEG files use

fn packet(region: &str) -> String {
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{RDF}"><rdf:Description rdf:about="" xmlns:Iptc4xmpExt="{IPTC_EXT}"><Iptc4xmpExt:ImageRegion><rdf:Bag>{region}</rdf:Bag></Iptc4xmpExt:ImageRegion></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="r"?>"#
    )
}

fn region(role: &str, boundary: &str) -> String {
    format!(
        r#"<rdf:li rdf:parseType="Resource"><Iptc4xmpExt:RegionBoundary rdf:parseType="Resource">{boundary}</Iptc4xmpExt:RegionBoundary><Iptc4xmpExt:rRole><rdf:Bag><rdf:li rdf:parseType="Resource"><Iptc4xmpExt:Identifier><rdf:Bag><rdf:li>http://cv.iptc.org/newscodes/imageregionrole/{role}</rdf:li></rdf:Bag></Iptc4xmpExt:Identifier></rdf:li></rdf:Bag></Iptc4xmpExt:rRole></rdf:li>"#
    )
}

const RECT: &str = "<Iptc4xmpExt:rbShape>rectangle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>relative</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>0.25</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>0.1</Iptc4xmpExt:rbY><Iptc4xmpExt:rbW>0.5</Iptc4xmpExt:rbW><Iptc4xmpExt:rbH>0.4</Iptc4xmpExt:rbH>";

fn assert_near(r: Option<ImageRegion>, want: [f64; 4]) {
    let r = r.expect("a region");
    let got = [r.left, r.top, r.right, r.bottom];
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} != {want:?}");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]
    /// A packet, a sidecar or an image's own XMP changed anywhere reads as a subject inside the
    /// image, or none, and never panics.
    #[test]
    fn mutated_packets_and_images_read_as_a_region_or_none(
        edits in proptest::collection::vec((0usize..2048, proptest::prelude::any::<u8>()), 0..24),
        pixels in (0u32..5000, 0u32..5000),
    ) {
        let xmp = packet(&region("mainSubjectArea", RECT));
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(u16::try_from(2 + JPEG_XMP.len() + xmp.len()).unwrap_or(u16::MAX).to_be_bytes());
        jpeg.extend(JPEG_XMP);
        jpeg.extend(xmp.as_bytes());
        let mut packet_bytes = xmp.into_bytes();
        for (at, v) in &edits {
            let n = packet_bytes.len();
            packet_bytes[at % n] = *v;
            let n = jpeg.len();
            jpeg[at % n] = *v;
        }
        for r in [main_subject_in(&packet_bytes, pixels), main_subject(&jpeg, None, pixels), main_subject(&jpeg, Some(&packet_bytes), pixels)].into_iter().flatten() {
            proptest::prop_assert!([r.left, r.top, r.right, r.bottom].iter().all(|v| (0.0..=1.0).contains(v)) && r.left < r.right && r.top < r.bottom);
        }
    }
}

#[test]
fn the_main_subject_is_the_region_with_its_role() {
    let xmp = packet(&(region("subjectArea", RECT.replace("0.25", "0.6").as_str()) + &region("mainSubjectArea", RECT)));
    assert_near(main_subject_in(xmp.as_bytes(), (100, 100)), [0.25, 0.1, 0.75, 0.5]);
    assert_eq!(main_subject_in(packet(&region("cropping", RECT)).as_bytes(), (100, 100)), None);
}

#[test]
fn fields_as_attributes_and_pixel_units_read_too() {
    let li = r#"<rdf:li><rdf:Description><Iptc4xmpExt:RegionBoundary Iptc4xmpExt:rbShape="rectangle" Iptc4xmpExt:rbUnit="pixel" Iptc4xmpExt:rbX="50" Iptc4xmpExt:rbY="20" Iptc4xmpExt:rbW="100" Iptc4xmpExt:rbH="40"/><Iptc4xmpExt:rRole><rdf:Bag><rdf:li rdf:resource="http://cv.iptc.org/newscodes/imageregionrole/mainSubjectArea"/></rdf:Bag></Iptc4xmpExt:rRole></rdf:Description></rdf:li>"#;
    assert_near(main_subject_in(packet(li).as_bytes(), (200, 80)), [0.25, 0.25, 0.75, 0.75]);
}

#[test]
fn a_circle_and_a_polygon_are_the_rectangles_around_them() {
    let circle = "<Iptc4xmpExt:rbShape>circle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>pixel</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>100</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>50</Iptc4xmpExt:rbY><Iptc4xmpExt:rbRx>20</Iptc4xmpExt:rbRx>";
    assert_near(main_subject_in(packet(&region("mainSubjectArea", circle)).as_bytes(), (200, 100)), [0.4, 0.3, 0.6, 0.7]);
    let vertex = |x: f64, y: f64| {
        format!(r#"<rdf:li rdf:parseType="Resource"><Iptc4xmpExt:rbX>{x}</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>{y}</Iptc4xmpExt:rbY></rdf:li>"#)
    };
    let polygon = format!(
        "<Iptc4xmpExt:rbShape>polygon</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>relative</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbVertices><rdf:Seq>{}{}{}</rdf:Seq></Iptc4xmpExt:rbVertices>",
        vertex(0.2, 0.3),
        vertex(0.6, 0.1),
        vertex(0.5, 0.8)
    );
    assert_near(main_subject_in(packet(&region("mainSubjectArea", &polygon)).as_bytes(), (10, 10)), [0.2, 0.1, 0.6, 0.8]);
}

#[test]
fn a_flat_or_unknown_region_and_broken_xml_are_none() {
    assert_eq!(main_subject_in(packet(&region("mainSubjectArea", &RECT.replace("0.5<", "0<"))).as_bytes(), (1, 1)), None);
    assert_eq!(main_subject_in(packet(&region("mainSubjectArea", &RECT.replace("rectangle", "star"))).as_bytes(), (1, 1)), None);
    assert_eq!(main_subject_in(b"<x:xmpmeta", (1, 1)), None);
    assert_eq!(main_subject_in(&[0xff, 0xfe, 0x00], (1, 1)), None);
}

#[test]
fn the_sidecar_comes_before_the_image_s_own() {
    let own = packet(&region("mainSubjectArea", RECT));
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    let len = (2 + JPEG_XMP.len() + own.len()) as u16;
    jpeg.extend(len.to_be_bytes());
    jpeg.extend(JPEG_XMP);
    jpeg.extend(own.as_bytes());
    jpeg.extend([0xff, 0xda, 0, 2]);
    assert_near(main_subject(&jpeg, None, (1, 1)), [0.25, 0.1, 0.75, 0.5]);
    let sidecar = packet(&region("mainSubjectArea", &RECT.replace("0.25", "0.4")));
    assert_near(main_subject(&jpeg, Some(sidecar.as_bytes()), (1, 1)), [0.4, 0.1, 0.9, 0.5]);
    // A sidecar naming no main subject leaves the image's own.
    assert_near(main_subject(&jpeg, Some(b"<x/>"), (1, 1)), [0.25, 0.1, 0.75, 0.5]);
}

#[test]
fn png_and_webp_packets_are_found() {
    let own = packet(&region("mainSubjectArea", RECT));
    let mut itxt = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
    itxt.extend(own.as_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend((itxt.len() as u32).to_be_bytes());
    png.extend(b"iTXt");
    png.extend(&itxt);
    png.extend([0; 4]);
    assert_eq!(embedded_xmp(&png).as_deref(), Some(own.as_bytes()));
    let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
    webp.extend(b"VP8X");
    webp.extend(10u32.to_le_bytes());
    webp.extend([0; 10]);
    webp.extend(b"XMP ");
    webp.extend((own.len() as u32).to_le_bytes());
    webp.extend(own.as_bytes());
    assert_eq!(embedded_xmp(&webp).as_deref(), Some(own.as_bytes()));
    assert_eq!(embedded_xmp(b"GIF89a"), None);
}

/// A JPEG may pad any marker with 0xFF bytes, and has markers with no segment: neither hides its packet.
#[test]
fn a_jpeg_packet_after_fill_bytes_is_found() {
    let own = packet(&region("mainSubjectArea", RECT));
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0x01, 0xff, 0xff, 0xff, 0xe1];
    jpeg.extend(((2 + JPEG_XMP.len() + own.len()) as u16).to_be_bytes());
    jpeg.extend(JPEG_XMP);
    jpeg.extend(own.as_bytes());
    jpeg.extend([0xff, 0xda, 0, 2]);
    assert_near(main_subject(&jpeg, None, (1, 1)), [0.25, 0.1, 0.75, 0.5]);
    assert_eq!(embedded_xmp(&[0xff, 0xd8, 0xff, 0xff, 0xff]), None, "fill to the end");
}

#[test]
fn a_role_that_only_ends_like_main_subject_is_not_the_main_subject() {
    let xmp = packet(&region("notmainSubjectArea", RECT));
    assert_eq!(main_subject_in(xmp.as_bytes(), (100, 100)), None);
}

#[test]
fn a_pixel_radius_is_the_same_in_both_directions_on_a_one_pixel_strip() {
    let circle = "<Iptc4xmpExt:rbShape>circle</Iptc4xmpExt:rbShape><Iptc4xmpExt:rbUnit>pixel</Iptc4xmpExt:rbUnit><Iptc4xmpExt:rbX>0.5</Iptc4xmpExt:rbX><Iptc4xmpExt:rbY>5</Iptc4xmpExt:rbY><Iptc4xmpExt:rbRx>0.5</Iptc4xmpExt:rbRx>";
    assert_near(main_subject_in(packet(&region("mainSubjectArea", circle)).as_bytes(), (1, 10)), [0.0, 0.45, 1.0, 0.55]);
}
