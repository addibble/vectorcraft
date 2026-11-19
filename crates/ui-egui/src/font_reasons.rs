//! Why a face or a font index a host supplies (RFC-0034) couldn't be loaded, in the interface's
//! language: the web shell's fetches give these, and [`reason`] shows the font database's own. The
//! status line and Missing Fonts show them.

use crate::i18n::fmt;

/// The font database's reason `why` ([`vectorcraft_text::FontDb::settle`],
/// [`vectorcraft_text::FontDb::set_host_indexes`]) as the interface shows it: its messages are
/// English, translated as every engine message is ([`crate::i18n::msg`]); a reason given already
/// translated, or the server's own words, stays as it is.
pub fn reason(why: &str) -> String {
    if why == vectorcraft_text::UNREADABLE_FACE { tl!("it couldn't be read as a font").to_string() } else { crate::i18n::msg(why) }
}

/// Why the font database refused a face the host fetched ([`vectorcraft_text::FontDb::settle`]), as
/// the interface shows it: the host's own words for a fetch that failed, else a translated phrase.
pub fn refusal(why: &vectorcraft_text::Refusal) -> String {
    match why {
        vectorcraft_text::Refusal::Fetch(why) => why.clone(),
        vectorcraft_text::Refusal::Mismatch(e) => fmt(tl!("it isn't the file its index lists: {e}"), &[("e", &e.to_string())]),
        vectorcraft_text::Refusal::Unreadable => tl!("it couldn't be read as a font").to_string(),
    }
}

/// A face the index gives no URL for.
pub fn no_face_url() -> String {
    tl!("the index gives no URL for it").to_string()
}

/// A face whose SHA-256 in the index isn't one.
pub fn face_sha256_malformed() -> String {
    tl!("its SHA-256 must be 64 lowercase hexadecimal digits").to_string()
}

/// A `fonts` message giving more than `max` indexes.
pub fn too_many_indexes(max: usize) -> String {
    fmt(tl!("give at most {max} font indexes"), &[("max", &max.to_string())])
}

/// A font index given by a URL that isn't https.
pub fn index_not_https(url: &str) -> String {
    fmt(tl!("a font index's URL must be https: {url}"), &[("url", url)])
}

/// A font index given with a SHA-256 that isn't one.
pub fn index_sha256_malformed(url: &str) -> String {
    fmt(tl!("the SHA-256 of {url} must be 64 lowercase hexadecimal digits"), &[("url", url)])
}

/// A font index whose file doesn't have the SHA-256 given.
pub fn index_sha256_differs(url: &str) -> String {
    fmt(tl!("{url} doesn't have the SHA-256 given"), &[("url", url)])
}

/// A file past the most bytes it may have.
pub fn too_large(url: &str, max: usize) -> String {
    fmt(tl!("{url} is larger than {max} bytes"), &[("url", url), ("max", &max.to_string())])
}

/// A fetch of `url` the browser couldn't start, or that ran out of time.
pub fn not_fetched(url: &str) -> String {
    fmt(tl!("{url} couldn't be fetched in time"), &[("url", url)])
}

/// A server that answered with HTTP status `status`.
pub fn http_status(status: u16, url: &str) -> String {
    fmt(tl!("HTTP {status} for {url}"), &[("status", &status.to_string()), ("url", url)])
}

#[cfg(test)]
mod tests {
    /// Every reason is a `tl!` phrase the catalogs list for translators, and the font database's
    /// own reason is shown through one.
    #[test]
    fn the_reasons_are_translated_phrases() {
        let literals = crate::i18n::tests::tl_literals();
        for phrase in [
            "it couldn't be read as a font",
            "it isn't the file its index lists: {e}",
            "the index gives no URL for it",
            "its SHA-256 must be 64 lowercase hexadecimal digits",
            "give at most {max} font indexes",
            "a font index's URL must be https: {url}",
            "the SHA-256 of {url} must be 64 lowercase hexadecimal digits",
            "{url} couldn't be fetched in time",
            "{url} doesn't have the SHA-256 given",
            "{url} is larger than {max} bytes",
            "HTTP {status} for {url}",
        ] {
            assert!(literals.contains(phrase), "{phrase}");
        }
        assert_eq!(super::reason(vectorcraft_text::UNREADABLE_FACE), "it couldn't be read as a font");
        assert_eq!(super::refusal(&vectorcraft_text::Refusal::Unreadable), "it couldn't be read as a font");
        assert_eq!(super::refusal(&vectorcraft_text::Refusal::Fetch("HTTP 503".into())), "HTTP 503");
        assert_eq!(super::reason("HTTP 503"), "HTTP 503", "another reason as it is");
        // The font database's messages are scanned for translators as every engine message is.
        let messages = crate::i18n::tests::message_literals_in(&["text"]);
        for m in ["font index {id} failed its checks", "font index {id} is given twice", "the font indexes would list more than {max} font files"] {
            assert!(messages.contains(m), "{m}: {:?}", messages.iter().filter(|m| m.contains("font")).take(20).collect::<Vec<_>>());
        }
    }
}
