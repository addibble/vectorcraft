//! Fonts a host supplies (storytold/craft-contrib RFC-0034, as Illustrator's Auto-activate Adobe
//! Fonts): the font indexes a host gives ([`FontDb::set_host_indexes`]), the faces of them type asks
//! for, and their arrival ([`FontDb::settle`]).
//!
//! A host family is listed at once, with the styles its index lists, but it is no installed family
//! until a face of it arrives (section 5.1). Only type set in it asks for a face
//! ([`FontDb::style_face`]), of exactly its style as the index finds it (`Family::face`, section
//! 2.2): listing, samples, checks and every other lookup ask for nothing (section 2.3). The host
//! takes the faces asked for ([`FontDb::take_source_requests`]), fetches them and hands each back
//! to [`FontDb::settle`], which checks it against its entry before adding it (section 3), to the
//! faces type draws in and to the catalog the font pickers list. A face that fails is a missing
//! font until Missing Fonts' Activate asks for it again ([`FontDb::activate_source`], section 5.3).

use craft::font_catalog::{Limits, Source};
use craft_font_store_host as store;

use super::build::{style_italic, style_weight, weight_distance};
use super::names::norm;
use super::{Arc, FontDb, FontFace, HashMap, Mutex, RwLock};

/// Why [`FontDb::settle`] refused a face whose file the font database couldn't read, in English:
/// an interface shows it in its own language.
pub const UNREADABLE_FACE: &str = "it couldn't be read as a font";

/// A face of a host's font index, as the host fetches it: built from the index as it is when the
/// host takes the request ([`FontDb::take_source_requests`]), so its URLs are current. The host
/// fetches it from one of `urls` (the best first) and hands the bytes to [`FontDb::settle`]. Until
/// then type set in it draws in the fallback face.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSource {
    /// The family, as the index names it.
    pub family: String,
    /// The style type asked for it in.
    pub style: String,
    /// The index's entry for the file: its path, size, sha256, weight, slant and names.
    pub file: store::FontFile,
    /// Where the file is, the best first (`Index::file_urls`).
    pub urls: Vec<String>,
    /// Which take of the face this is: [`FontDb::settle`] settles only the latest one, so an older
    /// fetch of a face asked for again ends quietly. 0 for a face described, not taken
    /// ([`FontDb::host_source`]).
    pub take: u64,
}

impl FontSource {
    /// The face's identity: its family and its file.
    pub fn key(&self) -> FaceKey {
        FaceKey::new(&self.family, &self.file.sha256)
    }
}

/// A face of a host's font index: its family by [`family_key`] and its file's sha256. One file can
/// be listed under two families, and it is checked to be the family it is fetched as. Which index
/// lists it, and where, is no part of it: a face still listed after the host gives a new set is the
/// same.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FaceKey {
    pub family: String,
    pub sha256: String,
}

impl FaceKey {
    pub fn new(family: &str, sha256: &str) -> Self {
        FaceKey { family: family_key(family), sha256: sha256.to_string() }
    }

    /// Whether the face is of `family`, by any spelling [`family_key`] doesn't tell apart.
    pub fn is_of(&self, family: &str) -> bool {
        self.family == family_key(family)
    }
}

/// The one key every lookup of a host's family goes by: its letters and digits, lowercased, as the
/// font store's `verify_face` matches a fetched file's family to its entry (`Saira Extra Condensed`
/// is `Saira ExtraCondensed`), so a face that loads under its own spelling is still the index's.
/// A name with no letters or digits is its own key, as `verify_face` compares it as written.
pub(super) fn family_key(family: &str) -> String {
    let key = norm(family);
    if key.is_empty() { family.to_string() } else { key }
}

/// Where a face of a host's index is, once type has asked for it. (The framework's
/// `craft::ui::fonts::FaceState` is the sample painter's, for bytes the app holds.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    /// Type asked for it; the host hasn't taken it yet.
    Queued,
    /// The host took it and is fetching it, in the take numbered so ([`FontSource::take`]).
    Fetching(u64),
    /// Its file arrived, passed its checks and was added.
    Loaded,
    /// It couldn't be fetched, or failed its checks: only Activate asks for it again.
    Failed,
}

/// How [`FontDb::settle`] ended a face the host fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Its file passed its checks and was added: how many faces it added.
    Added(usize),
    /// It couldn't be fetched, or its file failed its checks: why. Missing Fonts offers Activate.
    Refused(String),
    /// No index the host gives lists it any longer, or it was asked for again meanwhile: dropped
    /// quietly, no failure.
    Stale,
}

/// How [`FontDb::listed_style`] matches a style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// That style only, by its letters and digits or, for a host's index, as `Family::face` finds
    /// it (`700`, `Semi Bold`).
    Exact,
    /// That style, else the family's nearest by weight and slant. Only an edit fitting type to a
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

/// One style a family lists: its name, weight, slant and origin, and the face of the host's index
/// that has it, when one does (also for a style an installed face has).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StyleRow {
    pub(crate) name: String,
    pub(crate) weight: f32,
    pub(crate) italic: bool,
    pub(crate) origin: Origin,
    pub(crate) file: Option<FaceKey>,
}

/// One font index a host gave, under its source ID (`host:<id>`).
#[derive(Debug)]
struct HostIndex {
    source: String,
    index: store::Index,
}

/// The font indexes a host gave, in the order given, and where each family is: the first index that
/// lists a family owns it, for every lookup.
#[derive(Debug, Default)]
struct Sources {
    indexes: Vec<HostIndex>,
    /// Each family, by [`family_key`]: its index and its place in that index's families.
    by_family: HashMap<String, (usize, usize)>,
    /// The families, as the owning indexes name them, sorted ([`FontDb::host_families`]).
    names: Arc<[String]>,
    /// How many font files the indexes list in all: at most [`FontDb::MAX_SOURCES`].
    count: usize,
}

impl Sources {
    /// The family `family` (by [`family_key`]) and the index owning it.
    fn family(&self, family: &str) -> Option<(&store::Index, &store::Family)> {
        let &(i, f) = self.by_family.get(&family_key(family))?;
        let index = &self.indexes.get(i)?.index;
        Some((index, index.families().get(f)?))
    }

    /// The owning family's entry for the face `key`, whatever index, place or path lists it.
    fn entry(&self, key: &FaceKey) -> Option<(&store::Index, &store::Family, &store::FontFile)> {
        let &(i, f) = self.by_family.get(&key.family)?;
        let index = &self.indexes.get(i)?.index;
        let family = index.families().get(f)?;
        let file = family.files.iter().find(|f| f.sha256 == key.sha256)?;
        Some((index, family, file))
    }

    /// Where each family is, after the indexes changed.
    fn rebuild(&mut self) {
        self.by_family.clear();
        self.count = 0;
        let mut names = vec![];
        for (i, h) in self.indexes.iter().enumerate() {
            for (f, family) in h.index.families().iter().enumerate() {
                self.count += family.files.len();
                if let std::collections::hash_map::Entry::Vacant(e) = self.by_family.entry(family_key(&family.family)) {
                    e.insert((i, f));
                    names.push(family.family.clone());
                }
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        self.names = names.into();
    }
}

/// The faces of the host's indexes type asked for: each face's state and the family and style type
/// asked for it in, and the faces queued for the host, in order. The queue is the only one: the host
/// takes from it as it has room.
#[derive(Debug, Default)]
struct Requests {
    faces: HashMap<FaceKey, (SourceState, String)>,
    /// The last take's number ([`FontSource::take`]).
    takes: u64,
    queue: std::collections::VecDeque<FaceKey>,
}

/// The family list and the host's families [`FontDb::served_families`] was built from, and its
/// answer.
type Served = (Arc<[String]>, Arc<[String]>, Arc<[String]>);

/// A database's host fonts: the indexes, the faces asked of them, and the styles their faces that
/// loaded have.
#[derive(Debug, Default)]
pub(super) struct HostFonts {
    /// Held while a set of indexes is put in place and while a face is checked against them and
    /// added, so a face the newer set leaves out is never added after it is in place.
    apply: Mutex<()>,
    sources: RwLock<Sources>,
    requests: Mutex<Requests>,
    /// Each style a face of a host's index that loaded has, by its family's [`family_key`] and the
    /// style's letters and digits: a style an installed or bundled face has too keeps that face's
    /// spelling ([`FontDb::style_rows`]).
    loaded: Mutex<std::collections::HashSet<(String, String)>>,
    /// Counts the changes to the faces asked for that add no face ([`FontDb::host_generation`]).
    generation: std::sync::atomic::AtomicU64,
    /// [`FontDb::served_families`] with the [`FontDb::family_list`] and the host's families it was
    /// built from.
    served: Mutex<Option<Served>>,
}

impl HostFonts {
    fn sources(&self) -> std::sync::RwLockReadGuard<'_, Sources> {
        self.sources.read().unwrap_or_else(|e| e.into_inner())
    }

    fn requests(&self) -> std::sync::MutexGuard<'_, Requests> {
        self.requests.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn loaded(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<(String, String)>> {
        self.loaded.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// How many font files `index` lists.
fn files_of(index: &store::Index) -> usize {
    index.families().iter().map(|f| f.files.len()).sum()
}

impl FontDb {
    /// The most font files the indexes a host gives may list in all ([`FontDb::set_host_indexes`]).
    pub const MAX_SOURCES: usize = 20_000;

    /// The font indexes a host gives (RFC-0034), in place of every index it gave before: each
    /// `(id, bytes)` an index in craft-font-index format (JSON or gzipped JSON), read as the source
    /// `host:<id>` and checked by the font store's rules (`Index::from_host_bytes`). Each set is the
    /// host's whole set: it adds an index by giving its set again with it (section 1.3), and takes
    /// one away by leaving it out. All or nothing: an index that fails its checks, or a set that
    /// would list more than [`FontDb::MAX_SOURCES`] files, changes nothing. A face the new set still
    /// lists keeps its state, save that one that failed is asked for again when type next draws it
    /// (section 5.3); what was asked of a face it doesn't list is forgotten, and its late arrival is
    /// [`Settled::Stale`]. Faces loaded stay for the session. Not an edit. Returns the families the
    /// indexes list, each once, in the order the font list shows them.
    pub fn set_host_indexes(&self, list: Vec<(String, Vec<u8>)>) -> Result<Vec<String>, String> {
        self.put_host_indexes(list, true)
    }

    /// Font indexes added beside the host's others, each replacing only the one of its ID: for tests
    /// that give the process's database an index of their own while others' stay.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn add_host_indexes(&self, list: Vec<(String, Vec<u8>)>) -> Result<Vec<String>, String> {
        self.put_host_indexes(list, false)
    }

    /// [`FontDb::set_host_indexes`] when `all`, else the indexes of `list` put in place of those of
    /// their IDs, the others kept.
    fn put_host_indexes(&self, list: Vec<(String, Vec<u8>)>, all: bool) -> Result<Vec<String>, String> {
        let mut read = Vec::with_capacity(list.len());
        for (id, bytes) in &list {
            let index = store::Index::from_host_bytes(bytes, id).map_err(|e| format!("font index {id}: {e}"))?;
            read.push(HostIndex { source: format!("host:{id}"), index });
        }
        #[cfg(any(test, feature = "test-fonts"))]
        let _change = crate::test_fonts::font_change();
        let _apply = self.host.apply.lock().unwrap_or_else(|e| e.into_inner());
        let mut sources = self.host.sources.write().unwrap_or_else(|e| e.into_inner());
        let replaced: Vec<String> = read.iter().map(|h| h.source.clone()).collect();
        let kept_files: usize = sources.indexes.iter().filter(|h| !all && !replaced.contains(&h.source)).map(|h| files_of(&h.index)).sum();
        let new_files: usize = read.iter().map(|h| files_of(&h.index)).sum();
        if kept_files.saturating_add(new_files) > Self::MAX_SOURCES {
            return Err(format!("the font indexes would list more than {max} font files", max = Self::MAX_SOURCES));
        }
        if all {
            sources.indexes = read;
        } else {
            for h in read {
                match sources.indexes.iter_mut().find(|k| k.source == h.source) {
                    Some(k) => *k = h,
                    None => sources.indexes.push(h),
                }
            }
        }
        sources.rebuild();
        self.prune_faces(&sources, all);
        let families = sources.names.to_vec();
        drop(sources);
        self.changed();
        Ok(families)
    }

    /// The faces asked for, brought in line with the indexes as they are now: a face still listed
    /// keeps its state, save that one that failed is forgotten when the host gave its whole set
    /// again (`given`); one no index lists is forgotten.
    fn prune_faces(&self, sources: &Sources, given: bool) {
        let mut requests = self.host.requests();
        requests.faces.retain(|key, (state, _)| sources.entry(key).is_some() && !(given && *state == SourceState::Failed));
        let Requests { faces, queue, .. } = &mut *requests;
        queue.retain(|key| faces.get(key).is_some_and(|(state, _)| *state == SourceState::Queued));
    }

    /// The host's index `id` taken away, and what was asked of its faces forgotten: for tests that
    /// give the process's database an index of their own and leave it as they found it.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn remove_host_index(&self, id: &str) {
        let source = format!("host:{id}");
        let _change = crate::test_fonts::font_change();
        let mut sources = self.host.sources.write().unwrap_or_else(|e| e.into_inner());
        sources.indexes.retain(|h| h.source != source);
        sources.rebuild();
        self.prune_faces(&sources, false);
        drop(sources);
        self.changed();
    }

    /// How many font files the host's indexes list.
    pub fn source_count(&self) -> usize {
        self.host.sources().count
    }

    /// The families the host's indexes list, sorted, as the indexes name them.
    pub fn host_families(&self) -> Arc<[String]> {
        self.host.sources().names.clone()
    }

    /// The host's families no loaded, installed or bundled family is by any spelling
    /// [`family_key`] doesn't tell apart (no face of them has arrived): what a font picker lists by
    /// name, without a sample, beside its catalog's (RFC-0034 section 2.3). Cheap to call every
    /// frame. A composite font of a host family's name is that composite font, which the pickers
    /// list already: its name isn't served.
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
        let mut cache = self.host.served.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((from, of, served)) = cache.as_ref()
            && Arc::ptr_eq(from, &list)
            && Arc::ptr_eq(of, &names)
        {
            return served.clone();
        }
        // A change to the composite fonts builds the family list again ([`FontDb::changed`]).
        let served = served();
        *cache = Some((list, names.clone(), served.clone()));
        served
    }

    /// The [`family_key`] of every loaded, installed and bundled family.
    pub(super) fn own_family_keys(&self) -> std::collections::HashSet<String> {
        let mut have: std::collections::HashSet<String> = self.read_faces().iter().map(|f| family_key(&f.family)).collect();
        have.extend(self.catalog.families().iter().map(|f| family_key(f)));
        have
    }

    /// Whether a host's index lists `family`.
    pub fn is_source(&self, family: &str) -> bool {
        self.host.sources().family(family).is_some()
    }

    /// The family a host's index lists, as the index names it, for `family` by any spelling
    /// [`family_key`] doesn't tell apart.
    pub fn source_family(&self, family: &str) -> Option<String> {
        self.host.sources().family(family).map(|(_, f)| f.family.clone())
    }

    /// Every face type has asked for and the host hasn't taken yet.
    pub fn take_source_requests(&self) -> Vec<FontSource> {
        self.take_source_requests_up_to(usize::MAX)
    }

    /// At most `max` of the faces type has asked for, in order, for the host to fetch and hand to
    /// [`FontDb::settle`]; each is taken once. Each is built from the index as it is now; a face no
    /// index lists any longer is dropped from the queue.
    pub fn take_source_requests_up_to(&self, max: usize) -> Vec<FontSource> {
        self.take_requests(max, |_| true)
    }

    /// The faces of `family` type has asked for, the others left queued: for tests that share the
    /// process's database.
    #[cfg(any(test, feature = "test-fonts"))]
    pub fn take_source_requests_of(&self, family: &str) -> Vec<FontSource> {
        self.take_requests(usize::MAX, |key| key.is_of(family))
    }

    /// At most `max` of the queued faces `wanted` takes, in order; the others stay queued.
    fn take_requests(&self, max: usize, wanted: impl Fn(&FaceKey) -> bool) -> Vec<FontSource> {
        let sources = self.host.sources();
        let mut requests = self.host.requests();
        let mut out = vec![];
        let mut kept = std::collections::VecDeque::new();
        while let Some(key) = requests.queue.pop_front() {
            if out.len() >= max || !wanted(&key) {
                kept.push_back(key);
                continue;
            }
            let Some((index, family, file)) = sources.entry(&key) else {
                requests.faces.remove(&key);
                continue;
            };
            requests.takes += 1;
            let take = requests.takes;
            let Some((state, style)) = requests.faces.get_mut(&key).filter(|(state, _)| *state == SourceState::Queued) else { continue };
            *state = SourceState::Fetching(take);
            out.push(FontSource {
                family: family.family.clone(),
                style: style.clone(),
                file: file.clone(),
                urls: index.file_urls(family, file),
                take,
            });
        }
        requests.queue = kept;
        out
    }

    /// Whether type has asked for faces the host hasn't taken yet.
    pub fn has_source_requests(&self) -> bool {
        !self.host.requests().queue.is_empty()
    }

    /// Whether the fetch of `src` (one take of a face) is still wanted: an index lists the face and
    /// this take is the face's. A host can stop one that isn't ([`FontDb::settle`] would end it as
    /// [`Settled::Stale`]), as when the host's newer set no longer lists the face.
    pub fn is_current_fetch(&self, src: &FontSource) -> bool {
        let key = &src.key();
        let fetching = self.host.requests().faces.get(key).is_some_and(|(s, _)| *s == SourceState::Fetching(src.take));
        fetching && self.host.sources().entry(key).is_some()
    }

    /// The host is done with the face `src` (one take of it): `fetched` its file's bytes, or why it
    /// couldn't be fetched. A face no index lists any longer, or not being fetched in this take, is
    /// [`Settled::Stale`]: nothing changes. A file is added only when the font store's
    /// `verify_face` passes against the index as it is now (its size and sha256, a font with
    /// outlines, the family, style and PostScript name its entry claims: section 3), to the faces
    /// type draws in and to the catalog the font pickers list; otherwise, as for a fetch that
    /// failed, it is [`Settled::Refused`].
    pub fn settle(&self, src: &FontSource, fetched: Result<Vec<u8>, String>) -> Settled {
        let key = &src.key();
        #[cfg(any(test, feature = "test-fonts"))]
        let _change = crate::test_fonts::font_change();
        // Until the face is added: a set of indexes put in place meanwhile would leave it out.
        let apply = self.host.apply.lock().unwrap_or_else(|e| e.into_inner());
        let checked = {
            let sources = self.host.sources();
            let state = self.host.requests().faces.get(key).map(|(s, _)| *s);
            let Some((_, family, file)) = sources.entry(key).filter(|_| state == Some(SourceState::Fetching(src.take))) else {
                return Settled::Stale;
            };
            // The font store's reason, in its words, after a phrase of the database's own.
            fetched.and_then(|bytes| {
                store::verify_face(family, file, &bytes).map(|()| bytes).map_err(|e| format!("it isn't the file its index lists: {e}"))
            })
        };
        #[cfg(test)]
        if let Some(hook) = BEFORE_ADD.with(std::cell::Cell::take) {
            hook(self);
        }
        let settled = match checked.and_then(|bytes| self.add_host_face(src, bytes)) {
            Ok(added) => (SourceState::Loaded, Settled::Added(added)),
            Err(why) => (SourceState::Failed, Settled::Refused(why)),
        };
        drop(apply);
        // Only while this take is still the face's: another may have begun meanwhile.
        if let Some((s, _)) = self.host.requests().faces.get_mut(key)
            && *s == SourceState::Fetching(src.take)
        {
            *s = settled.0;
        }
        match settled.1 {
            // Type draws in the new face: it is laid out again, and the family lists change.
            Settled::Added(_) => self.changed(),
            _ => self.host_changed(),
        }
        settled.1
    }

    /// The checked file `bytes` of the face `src` added to the faces type draws in and to the
    /// catalog the font pickers list. Returns how many faces it added; refused when type can draw in
    /// none of its faces (a font the font store's checks pass but the database can't read), so
    /// Missing Fonts offers Activate. A face already loaded from another file adds none and draws.
    fn add_host_face(&self, src: &FontSource, bytes: Vec<u8>) -> Result<usize, String> {
        let faces: Vec<(String, String)> = super::scan::enumerate_faces(&bytes).into_iter().map(|(_, f)| (f.family, f.style)).collect();
        #[cfg(test)]
        let added = if UNREADABLE.with(std::cell::Cell::get) { 0 } else { self.add_font(bytes.clone()) };
        #[cfg(not(test))]
        let added = self.add_font(bytes.clone());
        let drawn = |(family, style): &(String, String)| {
            self.read_faces().iter().any(|f| f.family.eq_ignore_ascii_case(family) && f.style.eq_ignore_ascii_case(style))
        };
        if added == 0 && !faces.iter().any(drawn) {
            return Err(UNREADABLE_FACE.to_string());
        }
        self.host.loaded().extend(faces.iter().map(|(family, style)| (family_key(family), norm(style))));
        // The font pickers list the catalog's families: the face joins them with its sample. The
        // catalog keeps a copy of its own: its `add_bytes` takes the bytes, and adding there first to
        // share them would lose the face for type whenever the catalog refuses it (its limits).
        if let Err(e) = self.catalog.add_bytes(bytes, Source::User, &Limits::default()) {
            log::warn!("{} {} is not in the font catalog: {e}", src.family, src.style);
        }
        Ok(added)
    }

    /// A face asked for changed state without adding a face (it failed, or Activate asked for it
    /// again): only what shows the faces' states follows ([`FontDb::host_generation`]). Type isn't
    /// laid out again and the family lists stay.
    fn host_changed(&self) {
        self.host.generation.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// A number that changes whenever a face of a host's index changes state without adding a face
    /// (it failed, or Activate asked for it again): what shows those states (Missing Fonts' rows,
    /// the Glyphs panel's note) keys on it beside [`FontDb::generation`], which changes when a face
    /// is added.
    pub fn host_generation(&self) -> u64 {
        self.host.generation.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The state of the face `key`, when type has asked for it.
    fn face_state(&self, key: &FaceKey) -> Option<SourceState> {
        self.host.requests().faces.get(key).map(|(s, _)| *s)
    }

    /// The face of the owning host index that type set in `family` and `style` draws: the file its
    /// `Family::face` finds for the style. A style the index has no file of has none: no nearer
    /// style is fetched in its place (RFC-0034 section 2.2).
    fn host_key(&self, family: &str, style: &str) -> Option<FaceKey> {
        let sources = self.host.sources();
        let (_, f) = sources.family(family)?;
        f.face(style).ok().map(|file| FaceKey::new(&f.family, &file.sha256))
    }

    /// The face of a host's index that `family` in `style` resolves to, as the host would fetch it
    /// (its entry and URLs), whether or not it has been asked for: the one read a host that loads
    /// faces itself needs (a headless renderer). `None` when no index lists the family, or its
    /// index has no file of that style.
    pub fn host_source(&self, family: &str, style: &str) -> Option<FontSource> {
        let sources = self.host.sources();
        let (index, f) = sources.family(family)?;
        let file = f.face(style).ok()?;
        Some(FontSource { family: f.family.clone(), style: style.to_string(), file: file.clone(), urls: index.file_urls(f, file), take: 0 })
    }

    /// Whether a loaded, installed or bundled face of `family` has `style` exactly: then no host face
    /// is asked for it.
    fn installed_has(&self, family: &str, style: &str) -> bool {
        matches!(self.listed_style(family, style, Fit::Exact).map(|l| l.origin), Some(Origin::Installed | Origin::Composite))
    }

    /// The face of a host's index type set in `family` and `style` asks for, when it is neither
    /// loaded nor failed and no installed face has the style. Cheap for a face asked for already, a
    /// face loaded and a style the index lacks: every layout asks.
    fn pending_source(&self, family: &str, style: &str) -> Option<FaceKey> {
        let key = self.host_key(family, style)?;
        match self.face_state(&key) {
            Some(SourceState::Loaded | SourceState::Failed) => None,
            Some(SourceState::Queued | SourceState::Fetching(_)) => Some(key),
            None => (!self.installed_has(family, style)).then_some(key),
        }
    }

    /// Whether `family` in `style` is a face of a host's index on its way, or to be asked for by type
    /// set in it.
    pub fn is_pending_source(&self, family: &str, style: &str) -> bool {
        self.pending_source(family, style).is_some()
    }

    /// Type set in `family` and `style` is drawn in `drawn`: when that isn't the style and a host's
    /// index has it, its face is asked for, once ([`FontDb::style_face`], the one place type takes
    /// its face). A composite font asks for its base font's.
    pub(super) fn request_host_face(&self, family: &str, style: &str, drawn: &FontFace) {
        if self.host.sources().indexes.is_empty() {
            return;
        }
        let (family, style) = self.composite_base(family).unwrap_or_else(|| (family.to_string(), style.to_string()));
        let (family, style) = self.canonical(&family, &style);
        let ns = norm(&style);
        if family_key(&drawn.family) == family_key(&family) && (norm(&drawn.style) == ns || drawn.keys.styles.contains(&ns)) {
            return;
        }
        let Some(key) = self.pending_source(&family, &style) else { return };
        let mut requests = self.host.requests();
        if let std::collections::hash_map::Entry::Vacant(e) = requests.faces.entry(key.clone()) {
            e.insert((SourceState::Queued, style));
            requests.queue.push_back(key);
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
        let mut requests = self.host.requests();
        if let Some((state, _)) = requests.faces.get_mut(&key) {
            *state = SourceState::Queued;
        }
        requests.queue.push_back(key);
        drop(requests);
        self.host_changed();
        true
    }

    /// The styles `family` lists, each once by its letters and digits: those of its loaded and
    /// installed faces (as its first loaded version describes each), then those of the host's index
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
        let mut installed = |name: &str, weight: f32, italic: bool| {
            if !v.iter().any(|r| norm(&r.name) == norm(name)) {
                v.push(StyleRow { name: name.to_string(), weight, italic, origin: Origin::Installed, file: None });
            }
        };
        for f in self.read_faces().iter().filter(|f| f.family.eq_ignore_ascii_case(&family)) {
            installed(&f.style, f.weight, f.italic);
        }
        for f in self.catalog.styles(&family) {
            installed(&f.style, f.weight, f.italic);
        }
        for row in self.index_rows(&family) {
            match v.iter_mut().find(|r| norm(&r.name) == norm(&row.name)) {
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
        for row in self.index_rows(family) {
            match v.iter_mut().find(|(_, _, s)| norm(s) == norm(&row.name)) {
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
        let own = |style: &str| !self.host.loaded().contains(&(key.clone(), norm(style)));
        self.read_faces().iter().any(|f| family_key(&f.family) == key && own(&f.style)) || self.catalog.styles(&family).iter().any(|f| own(&f.style))
    }

    /// Whether the loaded `style` of `family` that the host's index lists too is spelled as the
    /// index spells it: when a face of the index that loaded has it. A face of the index is fetched
    /// only for a style no installed or bundled face has, so such a style is the index's own.
    fn index_spelling(&self, family: &str, style: &str) -> bool {
        self.host.loaded().contains(&(family_key(family), norm(style)))
    }

    /// The styles of the host's index that owns `family`, each a name its `Family::face` finds the
    /// very file by: a static file's own style names (craft-font-index 1.3), by the first that finds
    /// it; else its weight names at normal width (each hundred a variable file's `wght` axis
    /// reaches); else its PostScript styles. A name that finds another file is left out, so every
    /// listed style resolves to the file that listed it.
    fn index_rows(&self, family: &str) -> Vec<StyleRow> {
        let sources = self.host.sources();
        let Some((_, f)) = sources.family(family) else { return vec![] };
        let mut rows: Vec<StyleRow> = vec![];
        for file in &f.files {
            let key = FaceKey::new(&f.family, &file.sha256);
            let finds_it = |name: &str| f.face(name).is_ok_and(|found| found.sha256 == file.sha256 && found.path == file.path);
            let (by_name, by_weight, by_postscript) = file_style_candidates(file);
            let mut named: Vec<_> = by_name.into_iter().filter(|(n, ..)| finds_it(n)).take(1).collect();
            if named.is_empty() {
                named.extend(by_weight.into_iter().filter(|(n, ..)| finds_it(n)));
            }
            if named.is_empty() {
                named.extend(by_postscript.into_iter().filter(|(n, ..)| finds_it(n)));
            }
            for (name, weight, italic) in named {
                if !rows.iter().any(|r| norm(&r.name) == norm(&name)) {
                    rows.push(StyleRow { name, weight, italic, origin: Origin::Host(key.clone()), file: Some(key.clone()) });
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
    /// gives that, else the nearest by weight and slant, a tie going to a style named by weight and
    /// slant alone, then to the first in the listed order. `None` when the family lists no style, or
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
        let (weight, italic) =
            store::parse_style(style).map(|(w, i)| (f32::from(w), i)).unwrap_or_else(|| (style_weight(style), style_italic(style)));
        let distance = |r: &StyleRow| weight_distance(r.weight, r.italic, weight, italic);
        // A tie goes to a style named by weight and slant alone (Regular over Condensed at 400), then
        // to the first in the listed order, so what an edit stores doesn't depend on which faces
        // loaded first.
        let width = |r: &StyleRow| u8::from(store::parse_style(&r.name).is_none());
        rows.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)).then(width(a).cmp(&width(b)))).map(listed)
    }

    /// The family and style of the face a host's font index lists by exactly the PostScript name
    /// `name` (RFC-0034 section 2.2: no looser match), in the index that owns its family. The style
    /// is the row named by the PostScript name's style, else the row at the file's own weight and
    /// slant.
    pub fn host_postscript(&self, name: &str) -> Option<Listed> {
        let (family, key, weight, italic) = {
            let sources = self.host.sources();
            // The first index that lists the name and owns the face's family: an index that lists
            // it under a family another index owns is passed over.
            let owns = |i: usize, family: &str| sources.by_family.get(&family_key(family)).map(|&(at, _)| at) == Some(i);
            let (_, face) = sources
                .indexes
                .iter()
                .enumerate()
                .find_map(|(i, h)| h.index.find_postscript(name).ok().filter(|f| owns(i, &f.family.family)).map(|f| (i, f)))?;
            (face.family.family.clone(), FaceKey::new(&face.family.family, &face.file.sha256), f32::from(face.file.weight), face.file.is_italic())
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
    /// Tests: run once by [`FontDb::settle`] after it checked a face and before it adds it.
    static BEFORE_ADD: std::cell::Cell<Option<BeforeAdd>> = const { std::cell::Cell::new(None) };
}

/// Tests: what [`BEFORE_ADD`] runs.
#[cfg(test)]
type BeforeAdd = Box<dyn FnOnce(&FontDb)>;

/// The names a file of a host's index may be listed by, each with its weight and slant.
type Candidates = Vec<(String, f32, bool)>;

/// A file's candidate style names ([`FontDb::index_rows`]): a static file's own style names
/// (craft-font-index 1.3's `names`, a variable file's aren't read) at the file's own weight and slant;
/// its weight names at normal width (each hundred a variable file's `wght` axis reaches, both slants
/// when its `ital` axis reaches both; a static file's own weight by its number when it has no name);
/// and its PostScript styles (each PostScript name's part after its `-`).
fn file_style_candidates(file: &store::FontFile) -> (Candidates, Candidates, Candidates) {
    let own = (f32::from(file.weight), file.is_italic());
    let by_name = if file.is_variable() { vec![] } else { file.names.iter().map(|n| (n.clone(), own.0, own.1)).collect() };
    let by_postscript = file.postscript.iter().filter_map(|p| p.split_once('-')).map(|(_, s)| (s.to_string(), own.0, own.1)).collect();
    if !file.has_normal_width() {
        return (by_name, vec![], by_postscript);
    }
    let weights: Vec<u16> =
        if file.is_variable() { (1..=9).map(|w| w * 100).filter(|&w| file.has_weight(w, file.is_italic())).collect() } else { vec![file.weight] };
    let slants: Vec<bool> = [false, true].into_iter().filter(|&i| weights.first().is_some_and(|&w| file.has_weight(w, i))).collect();
    let mut out = vec![];
    for italic in slants {
        for &w in &weights {
            let name = match w {
                100 => "Thin".to_string(),
                200 => "ExtraLight".to_string(),
                300 => "Light".to_string(),
                400 => "Regular".to_string(),
                500 => "Medium".to_string(),
                600 => "SemiBold".to_string(),
                700 => "Bold".to_string(),
                800 => "ExtraBold".to_string(),
                900 => "Black".to_string(),
                _ => w.to_string(),
            };
            let name = match (italic, name.as_str()) {
                (false, _) => name,
                (true, "Regular") => "Italic".to_string(),
                (true, _) => format!("{name} Italic"),
            };
            out.push((name, f32::from(w), italic));
        }
    }
    (by_name, out, by_postscript)
}

#[cfg(test)]
mod tests;
