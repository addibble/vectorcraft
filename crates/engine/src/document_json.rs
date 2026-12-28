//! The document model as JSON, read and changed a part at a time: `document.query` ([`query`]),
//! `document.schema` ([`schema`]) and `document.jsonPatch` ([`patch`]), whose commands are in
//! `cmd/document_json.rs`.
//!
//! All three work on one form of the JSON, [`saved_form`]: the form a saved file holds and
//! `document.json` answers, so a pointer one of them gives names the same object in the others and
//! in the file.

use serde_json::Value;
use vectorcraft_doc::Document;

pub mod patch;
pub mod query;
pub mod schema;

/// `d`'s JSON as a saved file holds it: a field at its default may be left out, and each clip's
/// clipping path is its first child, where the open document keeps it on top of its art.
pub(crate) fn saved_form(d: &Document) -> Result<Value, vectorcraft_format::FormatError> {
    vectorcraft_format::document_json(d.clone())
}
