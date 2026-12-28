//! Fonts a host supplies (storytold/craft-contrib RFC-0034): the font indexes a host gives
//! ([`FontDb::set_host_indexes`]), the faces of them type asks for, and their arrival
//! ([`FontDb::settle`]).
//!
//! A host's family is listed at once ([`FontDb::host_families`]), but it is no available family
//! until a face of it arrives (section 5.1). Only type set in it asks for a face
//! ([`FontDb::style_face`]): the file the index's `Family::face` finds for its style (section 2.2).
//! Every other lookup asks for nothing (section 2.3). The host takes the faces asked for
//! ([`FontDb::take_face_requests`]), fetches them and hands each back to [`FontDb::settle`], which
//! checks it against its entry before adding it to the faces type draws in (section 3).
//!
//! A face is its family and its file's path and sha256, whichever index lists it: bytes that pass
//! the check against the entry the host's indexes list now are that face, however they were
//! fetched.

use std::collections::HashSet;
use std::collections::hash_map::Entry;

use craft::font_catalog::Source;
use craft_font_store as store;

use super::build::{StyleAsked, css_style_name, face_width, rank_order, style_italic, style_weight};
use super::names::norm;
use super::{Arc, FontDb, FontFace, HashMap};

/// Why [`FontDb::settle`] refused a face whose file the font database couldn't read, in English:
/// an interface shows it in its own language ([`Refusal::Unreadable`]).
pub const UNREADABLE_FACE: &str = "it couldn't be read as a font";

/// A face of a host's font index for the host to fetch, built from the index as it is when the
/// host takes it ([`FontDb::take_face_requests`]). The host fetches it from one of `urls` (the best
/// first) and hands the bytes to [`FontDb::settle`]. Until then type set in it draws in the face
/// the database gives meanwhile: the family's nearest loaded style, else the fallback face.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceRequest {
    /// The family, as the index names it.
    pub family: String,
    /// The style type asked for it in.
    pub style: String,
    /// The index's entry for the file: its path, size, sha256, weight and slant.
    pub file: store::FontFile,
    /// Where the file is, the best first (`Index::file_urls`).
    pub urls: Vec<String>,
    /// Which take of the face this is: only the latest can fail it.
    take: u64,
}

impl FaceRequest {
    /// The face's identity: its family and its file.
    pub fn key(&self) -> FaceKey {
        FaceKey::new(&self.family, &self.file)
    }
}

/// How [`FontDb::settle`] ended a face the host fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Its file passed its checks and was added: how many faces it added.
    Added(usize),
    /// It couldn't be fetched, or its file failed its checks: why.
    Refused(Refusal),
    /// The host's indexes don't list it any longer, it was added already, or it is the failure of
    /// a fetch type doesn't wait on now (a new set forgot the face, or it was taken again since,
    /// or this take was settled already): nothing changes.
    Stale,
}

/// Why [`FontDb::settle`] refused a face, for an interface to say in its own language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The host couldn't fetch it: the host's own reason.
    Fetch(String),
    /// Its file isn't the one its index lists (section 3).
    Mismatch(store::VerifyError),
    /// Its file passed the checks but the font database can't read a face of it ([`UNREADABLE_FACE`]).
    Unreadable,
}

impl std::fmt::Display for Refusal {
    /// The reason in English; an interface shows it in its own language (`Refusal` has no message
    /// of an `#[error]` the translators' scan would find, so the interface keeps the phrases).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Fetch(why) => f.write_str(why),
            Refusal::Mismatch(e) => write!(f, "it isn't the file its index lists: {e}"),
            Refusal::Unreadable => f.write_str(UNREADABLE_FACE),
        }
    }
}

/// Why [`FontDb::set_host_indexes`] refused a set of indexes: it changes nothing.
#[derive(Debug, thiserror::Error)]
pub enum HostIndexError {
    /// The index of this ID failed the font store's checks.
    #[error("font index {id} failed its checks")]
    Index {
        id: String,
        #[source]
        error: store::IndexError,
    },
    /// This ID is given twice.
    #[error("font index {id} is given twice")]
    Duplicate { id: String },
    /// The indexes list more font files in all than [`FontDb::MAX_SOURCES`].
    #[error("the font indexes would list more than {max} font files")]
    TooMany { max: usize },
}

/// How many font files `index` lists.
fn files_of(index: &store::Index) -> usize {
    index.families().iter().map(|f| f.files.len()).sum()
}

/// A face of a host's font index: its family by [`family_key`], and its file's path and sha256 (an
/// index may list the same bytes under two paths, each entry claiming its own style).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FaceKey {
    family: String,
    path: String,
    sha256: String,
}

impl FaceKey {
    fn new(family: &str, file: &store::FontFile) -> Self {
        FaceKey { family: family_key(family), path: file.path.clone(), sha256: file.sha256.clone() }
    }

    /// Whether the face is of `family`, by any spelling [`family_key`] doesn't tell apart.
    pub fn is_of(&self, family: &str) -> bool {
        self.family == family_key(family)
    }
}

/// The one key every lookup of a host's family goes by: its letters and digits, lowercased, as the
/// font store's `verify_face` matches a fetched file's family to its entry. Two families whose
/// names differ only so are one: the first the host's indexes list (Google Fonts lists both `Noto
/// Sans N Ko` and `Noto Sans NKo`). A name with no letters or digits is its own key.
fn family_key(family: &str) -> String {
    let key = norm(family);
    if key.is_empty() { family.to_string() } else { key }
}

/// Where a face of a host's index is, once type has asked for it. (The framework's
/// `craft::ui::fonts::FaceState` is the sample painter's, for bytes the app holds.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    /// Type asked for it; the host hasn't taken it yet.
    Queued,
    /// The host took it and is fetching it: its take ([`FaceRequest::take`]).
    Fetching(u64),
    /// Its file arrived, passed its checks and was added.
    Loaded,
    /// Its fetch failed, or its file failed its checks: asked for again once the host gives its
    /// indexes again, or when Activate asks for it (section 5.3).
    Failed,
}

/// How [`FontDb::listed_style`] matches a style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// That style only, by its letters and digits or, for a host's index, as `Family::face` finds
    /// it (`700`, `Semi Bold`).
    Exact,
    /// That style, else the family's nearest. Only an edit fitting type to a
    /// family uses it.
    Closest,
}

/// Where a listed style comes from ([`FontDb::listed_style`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A composite font of that name: the style is the type's own, and no index is asked.
    Composite,
    /// A loaded, installed or bundled face: nothing to fetch.
    Installed,
    /// A face of a host's index, fetched when type set in it is drawn.
    Host(FaceKey),
}

/// A family's style as [`FontDb::listed_style`] gives it: the family and style to store, their
/// weight and slant, and where the face comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub family: String,
    pub style: String,
    pub weight: f32,
    pub italic: bool,
    pub origin: Origin,
}

/// One style a family lists: its name, weight, width, slant and origin, and the face of the host's index
/// that has it, when one does (also for a style an installed face has).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StyleRow {
    pub(crate) name: String,
    pub(crate) weight: f32,
    /// Percent of normal.
    pub(crate) width: f32,
    pub(crate) italic: bool,
    pub(crate) origin: Origin,
    pub(crate) file: Option<FaceKey>,
}

/// The family list and the host's families [`FontDb::served_families`] was built from, and its
/// answer.
type Served = (Arc<[String]>, Arc<[String]>, Arc<[String]>);

/// The font indexes a host gave, where each family is, and the faces type asked of them.
#[derive(Debug, Default)]
pub(super) struct HostFonts {
    indexes: Vec<store::Index>,
    /// Each family, by [`family_key`]: its index and its place in that index's families. The first
    /// index that lists a family owns it.
    by_family: HashMap<String, (usize, usize)>,
    /// Each index's ID, as given, in the order of `indexes`.
    ids: Vec<String>,
    /// The families, as the owning indexes name them, sorted.
    names: Arc<[String]>,
    /// The faces type asked for, each with the style it asked in.
    faces: HashMap<FaceKey, (SourceState, String)>,
    /// The faces queued for the host, in the order type asked for them.
    queue: std::collections::VecDeque<FaceKey>,
    /// The takes so far: the next take's number.
    takes: u64,
    /// Each style a face of a host's index that loaded has, by its family's [`family_key`] and the
    /// style's letters and digits: a style an installed or bundled face has too keeps that face's
    /// spelling ([`FontDb::style_rows`]).
    loaded: std::collections::HashSet<(String, String)>,
    /// Counts the changes to the faces asked for that add no face ([`FontDb::host_generation`]).
    generation: u64,
    /// [`FontDb::served_families`] with the lists it was built from.
    served: Option<Served>,
}

impl HostFonts {
    /// The owning family's entry for the face `key`, and its index.
    fn entry(&self, key: &FaceKey) -> Option<(&store::Index, &store::Family, &store::FontFile)> {
        let &(i, f) = self.by_family.get(&key.family)?;
        let index = &self.indexes[i];
        let family = &index.families()[f];
        Some((index, family, family.files.iter().find(|f| f.path == key.path && f.sha256 == key.sha256)?))
    }

    /// The face type set in `family` and `style` draws: in the index that owns the family, the file
    /// its `Family::face` finds for the style. A style the index has no file of has none: no nearer
    /// style is fetched in its place (section 2.2).
    fn key_for(&self, family: &str, style: &str) -> Option<FaceKey> {
        let &(i, f) = self.by_family.get(&family_key(family))?;
        let family = &self.indexes[i].families()[f];
        family.face(style).ok().map(|file| FaceKey::new(&family.family, file))
    }
}

impl FontDb {
    /// The most font files the indexes a host gives may list in all ([`FontDb::set_host_indexes`]).
    pub const MAX_SOURCES: usize = 20_000;

    fn host(&self) -> std::sync::MutexGuard<'_, HostFonts> {
        self.host.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The font indexes a host gives (RFC-0034), in place of every index it gave before: each
    /// `(id, bytes)` an index in craft-font-index format (JSON or gzipped JSON), read as the source
    /// `host:<id>` (each ID once) and checked by the font store's rules (`Index::from_host_bytes`).
    /// Each set is the host's whole set: a host adds an index by giving its set again with it
    /// (section 1.3). All or nothing: a set refused changes nothing.
    ///
    /// Faces added stay for the session. Every other face asked for is forgotten, a failed one (a
    /// source the host adds again replaces the failed one, section 5.3) and one being fetched (a
    /// fetch the host lost is asked for again; one that arrives is still added while the set lists
    /// its file): type is laid out again ([`FontDb::generation`] changes), and type set in a family
    /// the set lists asks for its face. Not an edit. Returns the
    /// families the indexes list, each once, sorted.
    pub fn set_host_indexes(&self, list: Vec<(String, Vec<u8>)>) -> Result<Vec<String>, HostIndexError> {
        self.put_host_indexes(list, true)
    }

    /// Font indexes added beside the host's others, each replacing only the one of its ID: for tests
    /// that give the process's database an index of their own while others' stay.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn add_host_indexes(&self, list: Vec<(String, Vec<u8>)>) -> Result<Vec<String>, HostIndexError> {
        self.put_host_indexes(list, false)
    }

    /// The host's index `id` taken away, and what was asked of its faces forgotten: for tests that
    /// give the process's database an index of their own and leave it as they found it.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn remove_host_index(&self, id: &str) {
        let (indexes, ids) = {
            let host = &*self.host();
            let keep = |i: &usize| host.ids[*i] != id;
            let kept: Vec<usize> = (0..host.indexes.len()).filter(keep).collect();
            (kept.iter().map(|&i| host.indexes[i].clone()).collect::<Vec<_>>(), kept.iter().map(|&i| host.ids[i].clone()).collect::<Vec<_>>())
        };
        self.apply_host_indexes(indexes, ids, false);
    }

    /// [`FontDb::set_host_indexes`] when `all`, else the indexes of `list` put in place of those of
    /// their IDs, the others kept.
    fn put_host_indexes(&self, list: Vec<(String, Vec<u8>)>, all: bool) -> Result<Vec<String>, HostIndexError> {
        let mut read = Vec::with_capacity(list.len());
        let mut seen = std::collections::HashSet::new();
        for (id, bytes) in list {
            if !seen.insert(id.clone()) {
                return Err(HostIndexError::Duplicate { id });
            }
            match store::Index::from_host_bytes(&bytes, &id) {
                Ok(index) => read.push((id, index)),
                Err(error) => return Err(HostIndexError::Index { id, error }),
            }
        }
        let (mut indexes, mut ids) = (vec![], vec![]);
        if !all {
            let host = &*self.host();
            for (i, id) in host.ids.iter().enumerate() {
                if !seen.contains(id) {
                    indexes.push(host.indexes[i].clone());
                    ids.push(id.clone());
                }
            }
        }
        for (id, index) in read {
            indexes.push(index);
            ids.push(id);
        }
        let files: usize = indexes.iter().map(files_of).fold(0, usize::saturating_add);
        if files > Self::MAX_SOURCES {
            return Err(HostIndexError::TooMany { max: Self::MAX_SOURCES });
        }
        Ok(self.apply_host_indexes(indexes, ids, all))
    }

    /// `indexes` (each with its ID in `ids`) put in place of the host's: the families they list, the
    /// faces asked for forgotten as [`FontDb::set_host_indexes`] says when `all` the host's set is
    /// given; else (tests) those the indexes still list kept as they are.
    fn apply_host_indexes(&self, indexes: Vec<store::Index>, ids: Vec<String>, all: bool) -> Vec<String> {
        let mut by_family = HashMap::new();
        let mut names = vec![];
        for (i, index) in indexes.iter().enumerate() {
            for (f, family) in index.families().iter().enumerate() {
                if let std::collections::hash_map::Entry::Vacant(e) = by_family.entry(family_key(&family.family)) {
                    e.insert((i, f));
                    names.push(family.family.clone());
                }
            }
        }
        names.sort_by_cached_key(|n| n.to_lowercase());
        #[cfg(any(test, feature = "test-fonts"))]
        let _change = crate::test_fonts::font_change();
        {
            let host = &mut *self.host();
            self.host_families_given.store(!by_family.is_empty(), std::sync::atomic::Ordering::Release);
            (host.indexes, host.ids, host.by_family, host.names) = (indexes, ids, by_family, names.clone().into());
            if all {
                host.queue.clear();
                let faces = std::mem::take(&mut host.faces);
                host.faces = faces.into_iter().filter(|(_, (state, _))| *state == SourceState::Loaded).collect();
            } else {
                let faces = std::mem::take(&mut host.faces);
                let kept: HashMap<_, _> = faces.into_iter().filter(|(key, _)| host.entry(key).is_some()).collect();
                host.faces = kept;
                let HostFonts { faces, queue, .. } = &mut *host;
                queue.retain(|key| faces.get(key).is_some_and(|(state, _)| *state == SourceState::Queued));
            }
        }
        self.changed();
        names
    }

    /// How many font files the host's indexes list.
    pub fn source_count(&self) -> usize {
        self.host().indexes.iter().map(files_of).sum()
    }

    /// The families the host's indexes list, sorted, as the indexes name them. Not available
    /// families ([`FontDb::family_list`]) until a face of them arrives.
    pub fn host_families(&self) -> Arc<[String]> {
        self.host().names.clone()
    }

    /// At most `max` of the faces type has asked for, in the order it asked, for the host to fetch
    /// and hand to [`FontDb::settle`]; each is taken once, until a new set asks for it again
    /// ([`FontDb::set_host_indexes`]). The host settles each, also one it
    /// couldn't fetch, with its reason: until then type doesn't ask for it again.
    pub fn take_face_requests(&self, max: usize) -> Vec<FaceRequest> {
        let host = &mut *self.host();
        let mut out = vec![];
        while out.len() < max
            && let Some(key) = host.queue.pop_front()
        {
            let (Some((index, family, file)), Some((SourceState::Queued, style))) = (host.entry(&key), host.faces.get(&key)) else { continue };
            let take = host.takes;
            let req =
                FaceRequest { family: family.family.clone(), style: style.clone(), file: file.clone(), urls: index.file_urls(family, file), take };
            host.takes += 1;
            host.faces.insert(key, (SourceState::Fetching(take), req.style.clone()));
            out.push(req);
        }
        out
    }

    /// The host is done with the face `req`: `fetched` its file's bytes, or why it couldn't be
    /// fetched. Bytes are added only when the font store's `verify_face` passes against the entry
    /// the host's indexes list now (its size and sha256, a font with outlines, the family, style and
    /// PostScript name the entry claims: section 3), also from a fetch the host took before its
    /// last set. Otherwise, as for a fetch that failed, the face is [`Settled::Refused`], and type
    /// doesn't ask for it again until the host gives its indexes again; only the fetch type waits
    /// on fails it. A face the indexes don't list, added already, or a failure of an earlier fetch,
    /// is [`Settled::Stale`]. The arrival is no edit (section 4): a face added lays type out again
    /// as any font added does.
    pub fn settle(&self, req: &FaceRequest, fetched: Result<Vec<u8>, String>) -> Settled {
        let key = req.key();
        #[cfg(any(test, feature = "test-fonts"))]
        let _change = crate::test_fonts::font_change();
        let mut host = self.host();
        let state = host.faces.get(&key).map(|(state, _)| *state);
        let Some((_, family, file)) = host.entry(&key).filter(|_| state != Some(SourceState::Loaded)) else { return Settled::Stale };
        let refusal = match fetched.map(|bytes| store::verify_face(family, file, &bytes).map(|()| bytes)) {
            Ok(Ok(bytes)) => {
                // Checked against the entry under the host's lock; the face is added (the face
                // database's write lock, the font parsed) with it let go, and the entry looked at
                // again under it before the face counts as loaded. The other order, the faces'
                // lock taken while the host's is held, is the one [`FontDb::has_own_face`] avoids.
                drop(host);
                let added = self.add_host_face(&req.family, &req.style, bytes);
                host = self.host();
                let state = host.faces.get(&key).map(|(state, _)| *state);
                if host.entry(&key).is_none() || state == Some(SourceState::Loaded) {
                    return Settled::Stale;
                }
                match added {
                    Ok((added, loaded)) => {
                        host.loaded.extend(loaded);
                        host.faces.insert(key, (SourceState::Loaded, req.style.clone()));
                        return Settled::Added(added);
                    }
                    Err(refusal) => refusal,
                }
            }
            Ok(Err(why)) => Refusal::Mismatch(why),
            Err(why) => Refusal::Fetch(why),
        };
        let state = host.faces.get(&key).map(|(state, _)| *state);
        if state != Some(SourceState::Fetching(req.take)) {
            return Settled::Stale;
        }
        host.faces.insert(key, (SourceState::Failed, req.style.clone()));
        host.generation += 1;
        Settled::Refused(refusal)
    }

    /// The checked file `bytes` of the face `family` and `style` asked for, added to the faces type
    /// draws in and to the catalog the font pickers list ([`FontDb::add_session_font`]). Returns how many faces it added and the
    /// styles of host faces that loaded, as [`HostFonts::loaded`] keeps them (the caller adds them
    /// under the host's lock); refused when type can draw in none of its faces (a font the font
    /// store's checks pass but the database can't read), so Missing Fonts offers Activate. A face
    /// already loaded from another file adds none and draws. Takes no lock of the host's.
    fn add_host_face(&self, family: &str, style: &str, bytes: Vec<u8>) -> Result<(usize, Vec<(String, String)>), Refusal> {
        #[cfg(test)]
        assert!(self.host.try_lock().is_ok(), "a face is added without the host's lock held: lock order is faces, then host never the reverse");
        let faces: Vec<(String, String)> = super::scan::enumerate_faces(&bytes).into_iter().map(|(_, f)| (f.family, f.style)).collect();
        #[cfg(test)]
        let added = if UNREADABLE.with(std::cell::Cell::get) { Ok(0) } else { self.add_session_font(bytes) };
        #[cfg(not(test))]
        let added = self.add_session_font(bytes);
        let added = added.unwrap_or_else(|e| {
            log::warn!("{family} {style} can't be added to the fonts: {e}");
            0
        });
        let drawn = |(family, style): &(String, String)| {
            self.read_faces().iter().any(|f| f.family.eq_ignore_ascii_case(family) && f.style.eq_ignore_ascii_case(style))
        };
        if added == 0 && !faces.iter().any(drawn) {
            return Err(Refusal::Unreadable);
        }
        let loaded = faces.iter().map(|(family, style)| (family_key(family), norm(style))).collect();
        Ok((added, loaded))
    }

    /// Forgets which faces of the host's indexes were added, for type to ask again for any it no
    /// longer draws: a face whose bytes arrived while an installed file had the same face added
    /// nothing of its own, and goes when that file does ([`FontDb::load_system_fonts`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn forget_host_faces_loaded(&self) {
        let mut host = self.host();
        host.faces.retain(|_, (state, _)| *state != SourceState::Loaded);
        host.loaded.clear();
    }

    /// Type set in `family` and `style` is drawn in `drawn` (`None` when the database has no face):
    /// when that isn't the face named, and a host's index lists the family and a file for the style,
    /// that face is asked for, once ([`FontDb::style_face`], the one place type takes its face). A
    /// composite font of the name is the document's own, never a host's family (section 6). Every
    /// layout asks: cheap when no index is given and when `drawn` is the face named.
    pub(super) fn request_host_face(&self, family: &str, style: &str, drawn: Option<&FontFace>) {
        if !self.host_families_given.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        // As `family_key` compares, without building either key.
        let same = |a: &str, b: &str| {
            use super::names::norm_chars;
            if norm_chars(a).next().is_none() { a == b } else { norm_chars(a).eq(norm_chars(b)) }
        };
        let named = |d: &FontFace| same(&d.family, family) && same(&d.style, style);
        if drawn.is_some_and(named) || self.composite_font(family).is_some() {
            return;
        }
        // Any name of the family and of its style, as type asked for it.
        let (family, style) = self.canonical(family, style);
        let key = {
            let host = &*self.host();
            let Some(key) = host.key_for(&family, &style) else { return };
            if host.faces.contains_key(&key) {
                return;
            }
            key
        };
        // A style an installed or bundled face has is fetched from no host, however it is spelled:
        // by the name asked or by any name the index lists the file it finds by at the weight and
        // slant asked (`700` finds the file of Bold). A variable file's other weights are other styles.
        let rows: Vec<StyleRow> = self.index_rows(&family).into_iter().filter(|r| r.file.as_ref() == Some(&key)).collect();
        let named = rows.iter().find(|r| norm(&r.name) == norm(&style)).map(|r| (r.weight, r.italic));
        let asked = named.or_else(|| store::parse_style(&style).map(|(w, i)| (f32::from(w), i)));
        let mut names: Vec<String> = rows.into_iter().filter(|r| asked.is_none_or(|a| a == (r.weight, r.italic))).map(|r| r.name).collect();
        names.push(style.clone());
        if names.iter().any(|name| self.own_face_has(&family, name)) {
            return;
        }
        let host = &mut *self.host();
        if let std::collections::hash_map::Entry::Vacant(e) = host.faces.entry(key.clone()) {
            e.insert((SourceState::Queued, style));
            host.queue.push_back(key);
        }
    }
}

impl FontDb {
    /// The families the host's indexes list that no loaded, installed or bundled family is by any
    /// spelling [`family_key`] doesn't tell apart (no face of them has arrived): what a font picker
    /// lists by name, without a sample, beside its catalog's (RFC-0034 section 2.3). Cheap to call
    /// every frame. A composite font of a host family's name is that composite font, which the
    /// pickers list already: its name isn't served.
    pub fn served_families(&self) -> Arc<[String]> {
        let (list, names) = (self.family_list(), self.host_families());
        let served = || -> Arc<[String]> {
            let have = self.own_family_keys();
            names.iter().filter(|f| !have.contains(&family_key(f)) && self.composite_font(f).is_none()).cloned().collect()
        };
        // Composite fonts a guard of this thread lends are this thread's alone: not kept.
        if self.lends() {
            return served();
        }
        if let Some((from, of, served)) = self.host().served.as_ref()
            && Arc::ptr_eq(from, &list)
            && Arc::ptr_eq(of, &names)
        {
            return served.clone();
        }
        // A change to the composite fonts builds the family list again ([`FontDb::changed`]).
        let served = served();
        self.host().served = Some((list, names, served.clone()));
        served
    }

    /// The [`family_key`] of every loaded, installed and bundled family.
    fn own_family_keys(&self) -> std::collections::HashSet<String> {
        let mut have: std::collections::HashSet<String> = self.read_faces().iter().map(|f| family_key(&f.family)).collect();
        have.extend(self.document_faces().iter().map(|f| family_key(&f.family)));
        have.extend(self.lookup_catalog().families().iter().map(|f| family_key(f)));
        have
    }

    /// Whether a host's index lists `family`.
    pub fn is_source(&self, family: &str) -> bool {
        self.host().by_family.contains_key(&family_key(family))
    }

    /// The family a host's index lists, as the index names it, for `family` by any spelling
    /// [`family_key`] doesn't tell apart.
    pub fn source_family(&self, family: &str) -> Option<String> {
        let host = self.host();
        let &(i, f) = host.by_family.get(&family_key(family))?;
        Some(host.indexes[i].families()[f].family.clone())
    }

    /// Faces type has asked for that `family`'s only, the others left queued: for tests that share
    /// the process's database.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn take_face_requests_of(&self, family: &str) -> Vec<FaceRequest> {
        let host = &mut *self.host();
        let (mine, others): (Vec<FaceKey>, Vec<FaceKey>) = std::mem::take(&mut host.queue).into_iter().partition(|k| k.is_of(family));
        host.queue = others.into();
        let mut out = vec![];
        for key in mine {
            let (Some((index, family, file)), Some((SourceState::Queued, style))) = (host.entry(&key), host.faces.get(&key)) else { continue };
            let take = host.takes;
            let req =
                FaceRequest { family: family.family.clone(), style: style.clone(), file: file.clone(), urls: index.file_urls(family, file), take };
            host.takes += 1;
            host.faces.insert(key, (SourceState::Fetching(take), req.style.clone()));
            out.push(req);
        }
        out
    }

    /// Whether type has asked for faces the host hasn't taken yet.
    pub fn has_face_requests(&self) -> bool {
        !self.host().queue.is_empty()
    }

    /// Whether the fetch of `req` (one take of a face) is still wanted: an index lists the face and
    /// this take is the face's. A host can stop one that isn't ([`FontDb::settle`] would end it as
    /// [`Settled::Stale`]), as when the host's newer set no longer lists the face.
    pub fn is_current_fetch(&self, req: &FaceRequest) -> bool {
        let key = req.key();
        let host = self.host();
        host.entry(&key).is_some() && host.faces.get(&key).is_some_and(|(s, _)| *s == SourceState::Fetching(req.take))
    }

    /// A number that changes whenever a face of a host's index changes state without adding a face
    /// (it failed, or Activate asked for it again): what shows those states (Missing Fonts' rows,
    /// the Glyphs panel's note) keys on it beside [`FontDb::generation`], which changes when a face
    /// is added.
    pub fn host_generation(&self) -> u64 {
        self.host().generation
    }

    /// The face of the owning host index that type set in `family` and `style` draws: the file its
    /// `Family::face` finds for the style. A style the index has no file of has none: no nearer
    /// style is fetched in its place (RFC-0034 section 2.2).
    fn host_key(&self, family: &str, style: &str) -> Option<FaceKey> {
        self.host().key_for(family, style)
    }

    /// The state of the face `key`, when type has asked for it.
    fn face_state(&self, key: &FaceKey) -> Option<SourceState> {
        self.host().faces.get(key).map(|(s, _)| *s)
    }

    /// The face of a host's index that `family` in `style` resolves to, as the host would fetch it
    /// (its entry and URLs), whether or not it has been asked for: the one read a host that loads
    /// faces itself needs (a headless renderer). `None` when no index lists the family, or its
    /// index has no file of that style. Its take is 0.
    pub fn host_source(&self, family: &str, style: &str) -> Option<FaceRequest> {
        let host = self.host();
        let &(i, f) = host.by_family.get(&family_key(family))?;
        let index = &host.indexes[i];
        let family = &index.families()[f];
        let file = family.face(style).ok()?;
        Some(FaceRequest {
            family: family.family.clone(),
            style: style.to_string(),
            file: file.clone(),
            urls: index.file_urls(family, file),
            take: 0,
        })
    }

    /// Whether a loaded, installed or bundled face of `family` has `style` exactly: then no host face
    /// is asked for it.
    fn installed_has(&self, family: &str, style: &str) -> bool {
        matches!(self.listed_style(family, style, Fit::Exact).map(|l| l.origin), Some(Origin::Installed | Origin::Composite))
    }

    /// Whether `family` in `style` is a face of a host's index on its way, or to be asked for by type
    /// set in it.
    pub fn is_pending_source(&self, family: &str, style: &str) -> bool {
        let Some(key) = self.host_key(family, style) else { return false };
        match self.face_state(&key) {
            Some(SourceState::Loaded | SourceState::Failed) => false,
            Some(SourceState::Queued | SourceState::Fetching(_)) => true,
            None => !self.installed_has(family, style),
        }
    }

    /// Where the face type set in `family` and `style` asked of a host's index is: queued or being
    /// fetched, or failed; `None` when it is loaded, no host face, or not asked for.
    pub fn host_face_state(&self, family: &str, style: &str) -> Option<SourceState> {
        let (family, style) = self.canonical(family, style);
        let state = self.face_state(&self.host_key(&family, &style)?)?;
        (state != SourceState::Loaded && !self.installed_has(&family, &style)).then_some(state)
    }

    /// Whether the style of `family` that type in `style` would be fitted to ([`Fit::Closest`]) is a
    /// face of a host's index not loaded yet: what shows or previews the family has nothing to show
    /// for it, and fetches nothing.
    pub fn is_unloaded_host_style(&self, family: &str, style: &str) -> bool {
        if !self.is_source(family) {
            return false;
        }
        match self.listed_style(family, style, Fit::Closest).map(|l| l.origin) {
            Some(Origin::Host(key)) => self.face_state(&key) != Some(SourceState::Loaded),
            _ => false,
        }
    }

    /// The face of `family` in `style` a host's index lists, when it couldn't be loaded and the style
    /// isn't loaded some other way: what Activate asks for again.
    pub fn failed_source(&self, family: &str, style: &str) -> Option<FaceKey> {
        // By any of the family's names, as type asked for it ([`FontDb::request_host_face`]).
        let (family, style) = self.canonical(family, style);
        let key = self.host_key(&family, &style)?;
        (self.face_state(&key) == Some(SourceState::Failed) && !self.installed_has(&family, &style)).then_some(key)
    }

    /// Ask again for the face of `family` in `style` that couldn't be loaded ([`FontDb::failed_source`]):
    /// Missing Fonts' Activate. Returns whether it was asked for.
    pub fn activate_source(&self, family: &str, style: &str) -> bool {
        let Some(key) = self.failed_source(family, style) else { return false };
        let host = &mut *self.host();
        if let Some((state, _)) = host.faces.get_mut(&key) {
            *state = SourceState::Queued;
        }
        host.queue.push_back(key);
        host.generation += 1;
        true
    }
}

impl FontDb {
    /// The styles `family` lists, each once by its letters and digits: those of its loaded,
    /// installed and document's own faces (as its first loaded version describes each), then those of the host's index
    /// that owns the family. A style both have is the installed face's (nothing to fetch): under
    /// its own spelling, which text set in it stores and a style field matches exactly, unless the
    /// face is the index's own that loaded, whose style keeps the index's spelling so its name
    /// doesn't change when it loads ([`FontDb::index_spelling`]). Upright styles by weight, then
    /// italics.
    pub(crate) fn style_rows(&self, family: &str) -> Vec<StyleRow> {
        #[cfg(test)]
        ROW_BUILDS.with(|n| n.set(n.get() + 1));
        let (family, _) = self.canonical(family, "");
        let mut v: Vec<StyleRow> = Vec::new();
        // Each row's place by its name's letters and digits.
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut installed = |name: &str, weight: f32, width: f32, italic: bool| {
            if let Entry::Vacant(place) = places.entry(norm(name)) {
                place.insert(v.len());
                v.push(StyleRow { name: name.to_string(), weight, width, italic, origin: Origin::Installed, file: None });
            }
        };
        for f in self.read_faces().iter().filter(|f| f.family.eq_ignore_ascii_case(&family)) {
            installed(&f.style, f.weight, face_width(f), f.italic);
        }
        for f in self.lookup_catalog().styles(&family) {
            installed(&f.style, f.weight, f.width, f.italic);
        }
        for f in self.document_faces().iter().filter(|f| f.family.eq_ignore_ascii_case(&family)) {
            installed(&f.style, f.weight, face_width(f), f.italic);
        }
        for row in self.index_rows(&family) {
            match places.get(&norm(&row.name)).and_then(|at| v.get_mut(*at)) {
                Some(r) => {
                    if self.index_spelling(&family, &r.name) {
                        r.name = row.name;
                    }
                    r.file = row.file;
                }
                None => v.push(row),
            }
        }
        v.sort_by(|a, b| a.italic.cmp(&b.italic).then(a.weight.total_cmp(&b.weight)).then(a.name.cmp(&b.name)));
        v
    }

    /// [`FontDb::styles`]' styles `v` (slant, weight, name) with those of the host's index that owns
    /// `family`, a style both have spelled as [`FontDb::style_rows`] spells it.
    /// A composite font of the index's family's name takes none: it is that composite font
    /// ([`FontDb::listed_style`]).
    pub(super) fn add_index_styles(&self, family: &str, v: &mut Vec<(bool, f32, String)>) {
        if self.composite_font(family).is_some() {
            return;
        }
        let places: HashMap<String, usize> = v.iter().enumerate().rev().map(|(i, (_, _, s))| (norm(s), i)).collect();
        for row in self.index_rows(family) {
            match places.get(&norm(&row.name)).and_then(|at| v.get_mut(*at)) {
                Some((_, _, s)) => {
                    if self.index_spelling(family, s) {
                        *s = row.name;
                    }
                }
                None => v.push((row.italic, row.weight, row.name)),
            }
        }
    }

    /// Whether `family` has a face that isn't one of a host's index that loaded: an installed,
    /// bundled or added face. A style given for such a family is kept as given, as for any installed
    /// family (`text.replaceFont`); one a host's index alone supplies takes a style it lists.
    pub fn has_own_face(&self, family: &str) -> bool {
        let (family, _) = self.canonical(family, "");
        let key = family_key(&family);
        // The styles of its faces first, the face and catalog locks let go before the host's is
        // taken: no other path takes them in the other order ([`FontDb::settle`]).
        let mut styles: Vec<String> = self.read_faces().iter().filter(|f| family_key(&f.family) == key).map(|f| norm(&f.style)).collect();
        styles.extend(self.document_faces().iter().filter(|f| family_key(&f.family) == key).map(|f| norm(&f.style)));
        // The catalog has each host face that loaded as a user's face ([`FontDb::add_host_face`]): not its own.
        styles.extend(self.lookup_catalog().styles(&family).iter().filter(|f| f.source != Source::User).map(|f| norm(&f.style)));
        let host = self.host();
        styles.into_iter().any(|style| !host.loaded.contains(&(key.clone(), style)))
    }

    /// Whether `family` has a face of `style`, by its style or another name it answers to, that no
    /// host's index supplied (an installed, bundled or added face): the style is then no host's to
    /// fetch (RFC-0034 section 2.2), whatever spelling the document gives it. Unlike
    /// [`FontDb::installed_has`], a face of the index that loaded, which the catalog lists too,
    /// doesn't count.
    fn own_face_has(&self, family: &str, style: &str) -> bool {
        let (key, wanted) = (family_key(family), norm(style));
        // The faces' and the catalog's locks are let go before the host's is taken
        // ([`FontDb::has_own_face`]).
        let mut styles: Vec<String> = self
            .read_faces()
            .iter()
            .filter(|f| family_key(&f.family) == key && (norm(&f.style) == wanted || f.keys.styles.contains(&wanted)))
            .map(|f| norm(&f.style))
            .collect();
        styles.extend(self.document_faces().iter().filter(|f| family_key(&f.family) == key && norm(&f.style) == wanted).map(|f| norm(&f.style)));
        styles.extend(
            self.lookup_catalog().styles(family).iter().filter(|f| f.source != Source::User && norm(&f.style) == wanted).map(|f| norm(&f.style)),
        );
        let host = self.host();
        styles.into_iter().any(|style| !host.loaded.contains(&(key.clone(), style)))
    }

    /// Whether the loaded `style` of `family` that the host's index lists too is spelled as the
    /// index spells it: when a face of the index that loaded has it. A face of the index is fetched
    /// only for a style no installed or bundled face has, so such a style is the index's own.
    fn index_spelling(&self, family: &str, style: &str) -> bool {
        self.host().loaded.contains(&(family_key(family), norm(style)))
    }

    /// The styles of the host's index that owns `family`, each a name its `Family::face` finds the
    /// very file by: its weight names at normal width (each hundred a variable file's `wght` axis
    /// reaches); else its PostScript styles. A name that finds another file is left out, so every
    /// listed style resolves to the file that listed it.
    fn index_rows(&self, family: &str) -> Vec<StyleRow> {
        let host = self.host();
        let Some(&(i, f)) = host.by_family.get(&family_key(family)) else { return vec![] };
        let f = &host.indexes[i].families()[f];
        let mut rows: Vec<StyleRow> = vec![];
        let mut listed = HashSet::new();
        for file in &f.files {
            let key = FaceKey::new(&f.family, file);
            let finds_it = |name: &str| f.face(name).is_ok_and(|found| found.sha256 == file.sha256 && found.path == file.path);
            let (by_weight, by_postscript) = file_style_candidates(file);
            let mut named: Vec<_> = by_weight.into_iter().filter(|(n, ..)| finds_it(n)).collect();
            if named.is_empty() {
                named.extend(by_postscript.into_iter().filter(|(n, ..)| finds_it(n)));
            }
            for (name, weight, italic) in named {
                if listed.insert(norm(&name)) {
                    rows.push(StyleRow { name, weight, width: file.width, italic, origin: Origin::Host(key.clone()), file: Some(key.clone()) });
                }
            }
        }
        rows
    }

    /// The style of `family` that `style` is, as it is stored: the one way every caller matches a
    /// style ([`Fit`]). A composite font of that name keeps `style` as it is. Then the styles the
    /// family lists ([`FontDb::style_rows`]): [`Fit::Exact`] gives `style` itself, by its letters and
    /// digits, the style a legacy family name carries ([`FontDb::canonical`]), a name a loaded face
    /// answers to, or as the index's `Family::face` finds a file of one listed style; [`Fit::Closest`]
    /// gives that, else the nearest as [`FontDb::face`] ranks a family's faces, a tie going to the
    /// first in the listed order. `None` when the family lists no style, or
    /// none matches exactly.
    pub fn listed_style(&self, family: &str, style: &str, fit: Fit) -> Option<Listed> {
        if let Some(c) = self.composite_font(family) {
            let (weight, italic) = (style_weight(style), style_italic(style));
            return Some(Listed { family: c.name.clone(), style: style.to_string(), weight, italic, origin: Origin::Composite });
        }
        let rows = self.style_rows(family);
        if rows.is_empty() {
            return None;
        }
        let name = self.canonical(family, "").0;
        let name = if self.has_installed_family(&name) { name } else { self.source_family(&name).unwrap_or(name) };
        let listed =
            |r: &StyleRow| Listed { family: name.clone(), style: r.name.clone(), weight: r.weight, italic: r.italic, origin: r.origin.clone() };
        let ns = norm(style);
        if let Some(r) = rows.iter().find(|r| norm(&r.name) == ns) {
            return Some(listed(r));
        }
        // A legacy family name carries its style (`Hiragino Sans W6` with Regular is W6): the pair
        // as [`FontDb::canonical`] resolves it.
        let pair = norm(&self.canonical(family, style).1);
        if pair != ns
            && let Some(r) = rows.iter().find(|r| norm(&r.name) == pair)
        {
            return Some(listed(r));
        }
        // A name a loaded face answers to (`Book` for its Regular, `太字` for its Bold). An installed
        // family's faces answer to theirs once loaded: one cataloged but not loaded yet is loaded
        // for them, as [`FontDb::face`] loads it. Only installed files are read (none on the web):
        // no host face is fetched.
        self.load_family_files(&name);
        let alias = self.read_faces().iter().find(|f| f.family.eq_ignore_ascii_case(&name) && f.keys.styles.contains(&ns)).map(|f| norm(&f.style));
        if let Some(r) = alias.and_then(|a| rows.iter().find(|r| norm(&r.name) == a)) {
            return Some(listed(r));
        }
        // As the index finds a style: the row of that file at the weight asked; a file of one row has
        // only that one. A weight a variable file reaches without a name (`550`) is no row.
        if let Some(key) = self.host_key(&name, style) {
            let of_file: Vec<&StyleRow> = rows.iter().filter(|r| r.file.as_ref() == Some(&key)).collect();
            let wanted = store::parse_style(style);
            let at = of_file.iter().find(|r| wanted.is_some_and(|(w, i)| f32::from(w) == r.weight && i == r.italic));
            if let Some(r) = at.or(if of_file.len() == 1 { of_file.first() } else { None }) {
                return Some(listed(r));
            }
        }
        if fit == Fit::Exact {
            return None;
        }
        // As a lookup ranks the family's faces ([`FontDb::face`]); a tie goes to the first in the
        // listed order, so what an edit stores doesn't depend on which faces loaded first.
        let asked = store::parse_style(style).map_or_else(|| style.to_string(), |(w, i)| css_style_name(w, i));
        let asked = StyleAsked::new(&asked);
        let rank = |r: &StyleRow| asked.rank(r.width, r.weight, r.italic, &r.name);
        rows.iter().min_by(|a, b| rank_order(&rank(a), &rank(b))).map(listed)
    }

    /// The family and style of the face a host's font index lists by exactly the PostScript name
    /// `name` (RFC-0034 section 2.2: no looser match), in the index that owns its family. The style
    /// is the row named by the PostScript name's style, else the row at the file's own weight and
    /// slant.
    pub fn host_postscript(&self, name: &str) -> Option<Listed> {
        let (family, key, weight, italic) = {
            let host = self.host();
            // The first index that lists the name and owns the face's family: an index that lists
            // it under a family another index owns is passed over.
            let owns = |i: usize, family: &str| host.by_family.get(&family_key(family)).map(|&(at, _)| at) == Some(i);
            let (_, face) = host
                .indexes
                .iter()
                .enumerate()
                .find_map(|(i, index)| index.find_postscript(name).ok().filter(|f| owns(i, &f.family.family)).map(|f| (i, f)))?;
            (face.family.family.clone(), FaceKey::new(&face.family.family, face.file), f32::from(face.file.weight), face.file.is_italic())
        };
        let rows: Vec<StyleRow> = self.style_rows(&family).into_iter().filter(|r| r.file.as_ref() == Some(&key)).collect();
        let suffix = name.split_once('-').map(|(_, s)| norm(s));
        let row = suffix
            .and_then(|s| rows.iter().find(|r| norm(&r.name) == s))
            .or_else(|| rows.iter().find(|r| r.weight == weight && r.italic == italic))?;
        Some(Listed { family, style: row.name.clone(), weight: row.weight, italic: row.italic, origin: Origin::Host(key) })
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread listed a family's styles ([`FontDb::style_rows`]).
    static ROW_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: the database reads no face of a checked file ([`FontDb::add_host_face`]).
    static UNREADABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `w` is a weight CSS names (the hundreds).
fn is_css_weight(w: u16) -> bool {
    w.is_multiple_of(100) && (100..=900).contains(&w)
}

/// The names a file of a host's index may be listed by, each with its weight and slant.
type Candidates = Vec<(String, f32, bool)>;

/// A file's candidate style names ([`FontDb::index_rows`]): its weight names at normal width (each hundred a variable file's `wght` axis reaches, both slants
/// when its `ital` axis reaches both; a static file's own weight by its number when it has no name);
/// and its PostScript styles (each PostScript name's part after its `-`).
fn file_style_candidates(file: &store::FontFile) -> (Candidates, Candidates) {
    let own = (f32::from(file.weight), file.is_italic());
    let by_postscript = file.postscript.iter().filter_map(|p| p.split_once('-')).map(|(_, s)| (s.to_string(), own.0, own.1)).collect();
    if !file.has_normal_width() {
        return (vec![], by_postscript);
    }
    let weights: Vec<u16> =
        if file.is_variable() { (1..=9).map(|w| w * 100).filter(|&w| file.has_weight(w, file.is_italic())).collect() } else { vec![file.weight] };
    let slants: Vec<bool> = [false, true].into_iter().filter(|&i| weights.first().is_some_and(|&w| file.has_weight(w, i))).collect();
    let mut out = vec![];
    for italic in slants {
        for &w in &weights {
            // A static file's weight with no CSS name (450) is called what the file calls itself
            // (`Weight 450`), not the bare number: a document names it so.
            if !file.is_variable() && !is_css_weight(w) && !file.names.is_empty() {
                out.extend(file.names.iter().map(|n| (n.clone(), f32::from(w), italic)));
                continue;
            }
            let name = match (is_css_weight(w), italic) {
                (true, _) => css_style_name(w, italic),
                (false, true) => format!("{w} Italic"),
                (false, false) => w.to_string(),
            };
            out.push((name, f32::from(w), italic));
        }
    }
    (out, by_postscript)
}

#[cfg(test)]
mod served_tests;
#[cfg(test)]
mod tests;
