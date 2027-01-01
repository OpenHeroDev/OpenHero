use crate::avm1::{PropertyMap as Avm1PropertyMap, PropertyMap};
use crate::avm2::{Class as Avm2Class, Domain as Avm2Domain};
use crate::backend::audio::SoundHandle;
use crate::character::Character;
use crate::display_object::{Bitmap, DisplayObject, Graphic, MorphShape, Text};
use crate::font::{Font, FontDescriptor, FontLike, FontQuery, FontType};
use crate::import_cache::ImportCache;
use crate::shared_art::SharedArt;
use crate::string::AvmString;
use crate::tag_utils::{SwfMovie, SwfMovieWeak, SwfSlice};
use gc_arena::lock::RefLock;
use gc_arena::{Collect, Gc, Mutation};
use ruffle_render::backend::RenderBackend;
use ruffle_render::bitmap::BitmapHandle;
use ruffle_wstr::{WStr, WString};
use swf::CharacterId;

use crate::backend::ui::{FontDefinition, UiBackend};
use crate::font::DefaultFont;
use fnv::{FnvHashMap, FnvHashSet};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Collect)]
#[collect(no_drop)]
struct MovieSymbol<'gc>(SwfMovie<'gc>, CharacterId);

/// The mappings between class objects and library characters defined by
/// `SymbolClass`.
#[derive(Collect)]
#[collect(no_drop)]
pub struct Avm2ClassRegistry<'gc> {
    /// A list of AVM2 class objects and the character IDs they are expected to
    /// instantiate.
    class_map: HashMap<Avm2Class<'gc>, MovieSymbol<'gc>>,
}

impl Default for Avm2ClassRegistry<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'gc> Avm2ClassRegistry<'gc> {
    pub fn new() -> Self {
        Self {
            class_map: HashMap::new(),
        }
    }

    /// Retrieve the library symbol for a given AVM2 class object.
    ///
    /// A value of `None` indicates that this AVM2 class is not associated with
    /// a library symbol.
    pub fn class_symbol(&self, class_def: Avm2Class<'gc>) -> Option<(SwfMovie<'gc>, CharacterId)> {
        match self.class_map.get(&class_def) {
            Some(MovieSymbol(movie, symbol)) => Some((*movie, *symbol)),
            None => None,
        }
    }

    /// Associate an AVM2 class definition with a given library symbol.
    pub fn set_class_symbol(
        &mut self,
        class_def: Avm2Class<'gc>,
        movie: SwfMovie<'gc>,
        symbol: CharacterId,
    ) {
        if let Some(old) = self.class_map.get(&class_def) {
            if SwfMovie::ptr_eq(&movie, &old.0) && symbol != old.1 {
                // Flash player actually allows using the same class in multiple SymbolClass
                // entries in the same swf, with *different* symbol ids. Whichever one
                // is processed first will *win*, and the second one will be ignored.
                // We still log a warning, since we wouldn't expect this to happen outside
                // of deliberately crafted SWFs.
                tracing::warn!(
                    "Tried to overwrite class {:?} id={:?} with symbol id={:?} from same movie",
                    class_def,
                    old.1,
                    symbol,
                );
            }
            // If we're trying to overwrite the class with a symbol from a *different* SwfMovie,
            // then just ignore it. This handles the case where a Loader has a class that shadows
            // a class in the main swf (possibly with a different ApplicationDomain). This will
            // result in the original class from the parent being used, even when the child swf
            // instantiates the clip on the timeline.
            return;
        }
        self.class_map.insert(class_def, MovieSymbol(movie, symbol));
    }
}

/// Symbol library for a single given SWF.
#[derive(Collect)]
#[collect(no_drop)]
pub struct MovieLibrary<'gc> {
    swf: SwfMovie<'gc>,
    characters: HashMap<CharacterId, Character<'gc>>,
    export_characters: Avm1PropertyMap<'gc, CharacterId>,
    imported_assets: HashMap<AvmString<'gc>, CharacterId>,
    /// Explicit `ImportAssets`/`ImportAssets2` target movies for scoped export resolution (FA-17).
    imported_movies: Vec<SwfMovie<'gc>>,
    jpeg_tables: Option<SwfSlice>,
    fonts: FontMap<'gc>,
    avm2_domain: Option<Avm2Domain<'gc>>,
    #[collect(require_static)]
    shared_art: Option<Rc<SharedArt>>,
}

impl<'gc> MovieLibrary<'gc> {
    pub fn new(swf: SwfMovie<'gc>) -> Self {
        Self {
            swf,
            characters: HashMap::new(),
            imported_assets: HashMap::new(),
            imported_movies: Vec::new(),
            export_characters: Avm1PropertyMap::new(),
            jpeg_tables: None,
            fonts: Default::default(),
            avm2_domain: None,
            shared_art: None,
        }
    }

    /// Record an imported `SwfMovie` edge without deduplicating `SwfMovie` instances by URL (FA-17).
    pub fn register_imported_movie(&mut self, movie: SwfMovie<'gc>) {
        if !self
            .imported_movies
            .iter()
            .any(|m| SwfMovie::ptr_eq(m, &movie))
        {
            self.imported_movies.push(movie);
        }
    }

    /// What this movie shares with the other imports of its file, if it is one.
    /// (OpenHero patch.)
    pub fn shared_art(&self) -> Option<Rc<SharedArt>> {
        self.shared_art.clone()
    }

    /// Must be set before the movie defines anything.
    pub fn set_shared_art(&mut self, art: Rc<SharedArt>) {
        self.shared_art = Some(art);
    }

    pub fn imported_movies(&self) -> &[SwfMovie<'gc>] {
        &self.imported_movies
    }

    /// Registers a character; returns `true` if successful, or `false` if a character with
    /// the given ID already exists.
    pub fn register_character(&mut self, id: CharacterId, character: Character<'gc>) -> bool {
        use std::collections::hash_map::Entry;
        match self.characters.entry(id) {
            Entry::Vacant(e) => {
                if let Character::Font(font) = character {
                    self.fonts.register(font);
                }
                e.insert(character);
                true
            }
            Entry::Occupied(_) => {
                tracing::error!(
                    "Character ID collision: Tried to register ID {} twice in {}",
                    id,
                    self.swf.url()
                );
                false
            }
        }
    }

    /// Registers an export name for a given character ID.
    /// This character will then be instantiable from AVM1.
    /// Returns `false` if there is no such character.
    fn register_export(&mut self, id: CharacterId, export_name: AvmString<'gc>) -> bool {
        let character_exists = self.contains_character(id);
        debug_assert!(character_exists);
        if !character_exists {
            tracing::error!(
                "Tried to register export '{export_name}' for a non-existent character {id}"
            );
            return false;
        }

        self.export_characters.insert(export_name, id, false);
        true
    }

    pub fn register_font_name(&mut self, character_id: u16, font_name: &str) {
        let Some(Character::Font(font)) = self.character_by_id(character_id) else {
            return;
        };

        let descriptor = FontDescriptor::from_parts(
            font_name,
            font.descriptor().bold(),
            font.descriptor().italic(),
        );
        self.fonts.register_with_descriptor(font, &descriptor);
    }

    pub fn characters(&self) -> &HashMap<CharacterId, Character<'gc>> {
        &self.characters
    }

    pub fn export_characters(&self) -> &PropertyMap<'gc, CharacterId> {
        &self.export_characters
    }

    pub fn contains_character(&self, id: CharacterId) -> bool {
        self.characters.contains_key(&id)
    }

    pub fn character_by_id(&self, id: CharacterId) -> Option<Character<'gc>> {
        self.characters.get(&id).copied()
    }

    pub fn character_by_export_name(&self, name: &WStr) -> Option<(CharacterId, Character<'gc>)> {
        if let Some(id) = self.export_characters.get(name, false)
            && let Some(character) = self.characters.get(id)
        {
            return Some((*id, *character));
        }
        None
    }

    pub fn character_id_by_import_name(&self, name: &WStr) -> Option<CharacterId> {
        self.imported_assets.get(name).copied()
    }

    pub fn register_import(&mut self, name: AvmString<'gc>, id: CharacterId) {
        self.imported_assets.insert(name, id);
    }

    pub fn clear_imports(&mut self) {
        self.imported_assets.clear();
    }

    /// Instantiates the library item with the given character ID into a display object.
    /// The object must then be post-instantiated before being used.
    pub fn instantiate_by_id(
        &self,
        id: CharacterId,
        mc: &Mutation<'gc>,
    ) -> Option<DisplayObject<'gc>> {
        if let Some(&character) = self.characters.get(&id) {
            self.instantiate_display_object(id, character, mc)
        } else {
            tracing::error!(
                "Tried to instantiate a non-registered character ID {id} in {}",
                self.swf.url()
            );
            None
        }
    }

    /// Instantiates the library item with the given export name into a display object.
    /// The object must then be post-instantiated before being used.
    pub fn instantiate_by_export_name(
        &self,
        export_name: &WStr,
        mc: &Mutation<'gc>,
    ) -> Option<DisplayObject<'gc>> {
        if let Some((id, character)) = self.character_by_export_name(export_name) {
            self.instantiate_display_object(id, character, mc)
        } else {
            tracing::error!("Tried to instantiate a non-registered character {export_name}");
            None
        }
    }

    /// Instantiates the given character into a display object.
    /// The object must then be post-instantiated before being used.
    fn instantiate_display_object(
        &self,
        id: CharacterId,
        character: Character<'gc>,
        mc: &Mutation<'gc>,
    ) -> Option<DisplayObject<'gc>> {
        match character {
            Character::Bitmap(bitmap) => {
                let avm2_class = bitmap.avm2_class();
                let bitmap = bitmap.compressed().decode().unwrap();
                let bitmap = Bitmap::new(mc, id, bitmap, self.swf);
                bitmap.set_avm2_bitmapdata_class(mc, avm2_class);
                Some(bitmap.instantiate(mc).into())
            }
            Character::EditText(edit_text) => Some(edit_text.instantiate(mc).into()),
            Character::Graphic(graphic) => Some(graphic.instantiate(mc).into()),
            Character::MorphShape(morph_shape) => Some(morph_shape.instantiate(mc).into()),
            Character::MovieClip(movie_clip) => Some(movie_clip.instantiate(mc).into()),
            Character::Avm1Button(button) => Some(button.instantiate(mc).into()),
            Character::Avm2Button(button) => Some(button.instantiate(mc).into()),
            Character::Text(text) => Some(text.instantiate(mc).into()),
            Character::Video(video) => Some(video.instantiate(mc).into()),
            _ => {
                // Cannot instantiate non-display object
                None
            }
        }
    }

    pub fn get_font(&self, id: CharacterId) -> Option<Font<'gc>> {
        if let Some(&Character::Font(font)) = self.characters.get(&id) {
            Some(font)
        } else {
            None
        }
    }

    pub fn embedded_fonts(&self) -> Vec<Font<'gc>> {
        self.fonts.all()
    }

    /// Returns the `Graphic` with the given character ID.
    /// Returns `None` if the ID does not exist or is not a `Graphic`.
    pub fn get_graphic(&self, id: CharacterId) -> Option<Graphic<'gc>> {
        if let Some(&Character::Graphic(graphic)) = self.characters.get(&id) {
            Some(graphic)
        } else {
            None
        }
    }

    /// Returns the `MorphShape` with the given character ID.
    /// Returns `None` if the ID does not exist or is not a `MorphShape`.
    pub fn get_morph_shape(&self, id: CharacterId) -> Option<MorphShape<'gc>> {
        if let Some(&Character::MorphShape(morph_shape)) = self.characters.get(&id) {
            Some(morph_shape)
        } else {
            None
        }
    }

    pub fn get_sound(&self, id: CharacterId) -> Option<SoundHandle> {
        if let Some(Character::Sound(sound)) = self.characters.get(&id) {
            Some(*sound)
        } else {
            None
        }
    }

    /// Returns the `Text` with the given character ID.
    /// Returns `None` if the ID does not exist or is not a `Text`.
    pub fn get_text(&self, id: CharacterId) -> Option<Text<'gc>> {
        if let Some(&Character::Text(text)) = self.characters.get(&id) {
            Some(text)
        } else {
            None
        }
    }

    pub fn set_jpeg_tables(&mut self, data: SwfSlice) {
        if self.jpeg_tables.is_some() {
            // SWF spec says there should only be one JPEGTables tag.
            // TODO: What is the behavior when there are multiples?
            tracing::warn!("SWF contains multiple JPEGTables tags");
            return;
        }
        // Some SWFs have a JPEGTables tag with 0 length; ignore these.
        // (Does this happen when there is only a single DefineBits tag?)
        self.jpeg_tables = if data.is_empty() { None } else { Some(data) }
    }

    pub fn jpeg_tables(&self) -> Option<SwfSlice> {
        self.jpeg_tables.clone()
    }

    pub fn set_avm2_domain(&mut self, avm2_domain: Avm2Domain<'gc>) {
        self.avm2_domain = Some(avm2_domain);
    }

    /// Get the AVM2 domain this movie runs under.
    ///
    /// Note that the presence of an AVM2 domain does *not* indicate that this
    /// movie provides AVM2 code. For example, a movie may have been loaded by
    /// AVM2 code into a particular domain, even though it turned out to be
    /// an AVM1 movie, and thus this domain is unused.
    pub fn avm2_domain(&self) -> Avm2Domain<'gc> {
        self.avm2_domain.unwrap()
    }

    pub fn try_avm2_domain(&self) -> Option<Avm2Domain<'gc>> {
        self.avm2_domain
    }
}

pub struct MovieLibrarySource<'a, 'gc> {
    pub library: &'a MovieLibrary<'gc>,
}

impl ruffle_render::bitmap::BitmapSource for MovieLibrarySource<'_, '_> {
    fn bitmap_size(&self, id: u16) -> Option<ruffle_render::bitmap::BitmapSize> {
        if let Some(Character::Bitmap(bitmap)) = self.library.characters.get(&id) {
            Some(bitmap.compressed().size())
        } else {
            None
        }
    }

    fn bitmap_handle(&self, id: u16, backend: &mut dyn RenderBackend) -> Option<BitmapHandle> {
        let Some(Character::Bitmap(bitmap)) = self.library.characters.get(&id) else {
            return None;
        };

        match bitmap.bitmap_handle(backend) {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::error!("Failed to register bitmap character {id}: {e}");
                None
            }
        }
    }
}

/// All the movie libraries.
///
/// Each library hangs on its own movie ([`SwfMovie::set_library`]), so the
/// garbage collector frees the two together once nothing uses the movie any
/// more. A window that loads its movie anew each time it opens would
/// otherwise leave every earlier copy behind, with all the movies it imports.
/// (OpenHero patch.)
#[derive(Collect)]
#[collect(no_drop)]
struct MovieLibraries<'gc> {
    /// The libraries made since the last [`Self::settle`], which hangs them on
    /// their movies.
    fresh: HashMap<SwfMovie<'gc>, Box<MovieLibrary<'gc>>>,
    /// The movies whose library was handed out to be changed since then. The
    /// garbage collector has to hear of the change.
    lent: HashSet<SwfMovie<'gc>>,
    /// Every movie that was given a library, and may be gone by now.
    known: Vec<SwfMovieWeak<'gc>>,
}

/// A library where its movie keeps it.
type LibraryCell<'gc> = RefLock<MovieLibrary<'gc>>;

impl<'gc> MovieLibraries<'gc> {
    fn new() -> Self {
        Self {
            fresh: HashMap::new(),
            lent: HashSet::new(),
            known: Vec::new(),
        }
    }

    fn cell(movie: SwfMovie<'gc>) -> Option<Gc<'gc, LibraryCell<'gc>>> {
        // SAFETY: `settle` is the only one to set a movie's library, and it
        // sets a `LibraryCell`.
        movie.library().map(|library| unsafe { Gc::cast(library) })
    }

    fn get(&self, key: SwfMovie<'gc>) -> Option<&MovieLibrary<'gc>> {
        if let Some(library) = self.fresh.get(&key) {
            return Some(library);
        }
        // SAFETY: A movie's library is reached through here and
        // `get_or_insert_mut` alone, which borrow `self` for as long as they
        // lend it, so nothing changes it meanwhile. The garbage collector does
        // not run while a movie pointer such as `key` is held.
        Self::cell(key).map(|cell| unsafe { &*cell.as_ptr() })
    }

    fn get_or_insert_mut(&mut self, movie: SwfMovie<'gc>) -> &mut MovieLibrary<'gc> {
        if let Some(cell) = Self::cell(movie) {
            self.lent.insert(movie);
            // SAFETY: As in `get`; `self` is borrowed mutably here, so no
            // other library is lent at the same time.
            return unsafe { &mut *cell.as_ptr() };
        }
        self.fresh
            .entry(movie)
            .or_insert_with(|| Box::new(MovieLibrary::new(movie)))
    }

    /// Hangs new libraries on their movies, and tells the garbage collector
    /// which ones may have changed. Must run at the end of every change to the
    /// player, before the garbage collector does. Answers how many libraries
    /// were new.
    fn settle(&mut self, mc: &Mutation<'gc>) -> usize {
        let new = self.fresh.len();
        for (movie, library) in self.fresh.drain() {
            let cell: Gc<'gc, LibraryCell<'gc>> = Gc::new(mc, RefLock::new(*library));
            movie.set_library(mc, Gc::erase(cell));
            self.known.push(movie.downgrade());
        }
        for movie in self.lent.drain() {
            if let Some(cell) = Self::cell(movie) {
                Gc::write(mc, cell);
            }
        }
        new
    }

    fn known_movies(&self, mc: &Mutation<'gc>) -> impl Iterator<Item = SwfMovie<'gc>> {
        self.fresh
            .keys()
            .copied()
            .chain(self.known.iter().filter_map(|movie| movie.upgrade(mc)))
    }

    /// Forgets the movies that were freed. Answers how many there were, and
    /// how many are left.
    fn forget_freed(&mut self) -> (usize, usize) {
        let before = self.known.len();
        self.known.retain(|movie| !movie.is_dropped());
        (before - self.known.len(), self.known.len())
    }
}

/// Symbol library for multiple movies.
#[derive(Collect)]
#[collect(no_drop)]
pub struct Library<'gc> {
    /// All the movie libraries.
    movie_libraries: MovieLibraries<'gc>,

    /// The first movie to export each name. Being listed here keeps the movie,
    /// and a library keeps its exports, so it always still has it. There are no
    /// more of them than names. (OpenHero patch.)
    first_exporters: Avm1PropertyMap<'gc, SwfMovie<'gc>>,

    /// A cache of seen device fonts.
    // TODO: Descriptors shouldn't be stored in fonts. Fonts should be a list that we iterate and ask "do you match". A font can have zero or many names.
    device_fonts: FontMap<'gc>,

    /// "Global" embedded fonts, registered through AVM2 `Font.registerFont`.
    /// These should be checked before any Movie-specific library's own fonts.
    global_fonts: FontMap<'gc>,

    /// A set of which fonts we've asked from the backend already, to help with negative caching.
    /// If we've asked for a specific font, record it here and don't ask again.
    font_lookup_cache: FnvHashSet<FontQuery>,

    /// Cached font sort queries.
    font_sort_cache: FnvHashMap<FontQuery, Vec<Font<'gc>>>,

    /// The implementation names of each default font.
    default_font_names: FnvHashMap<DefaultFont, Vec<String>>,

    /// The cached list of implementations per default font.
    default_font_cache: FnvHashMap<(DefaultFont, bool, bool), Vec<Font<'gc>>>,

    /// A list of the symbols associated with specific AVM2 constructor
    /// prototypes.
    avm2_class_registry: Avm2ClassRegistry<'gc>,

    /// Stack of currently-preloading local `ImportAssets` URLs to break cycles.
    #[collect(require_static)]
    in_progress_imports: Vec<String>,

    /// The contents of the files local `ImportAssets` read. (OpenHero patch.)
    #[collect(require_static)]
    import_cache: ImportCache,

    #[collect(require_static)]
    cleanup: Cleanup,

    /// The pictures small text is drawn with. (OpenHero patch.)
    #[collect(require_static)]
    small_text: crate::font::SmallText,
}

/// When to free movies ahead of the garbage collector's own pace, which counts
/// objects and does not see how much memory a movie's shapes and pictures take.
/// (OpenHero patch.)
#[derive(Debug, Default)]
struct Cleanup {
    /// The movies loaded since the last time, and when the last of them was.
    loaded: usize,
    last: Option<web_time::Instant>,
}

impl Cleanup {
    /// So many new movies are worth it: about what one large window loads.
    const WORTH_IT: usize = 100;
    /// How long after the last new movie: a window that is opening is not held
    /// up for it.
    const QUIET: web_time::Duration = web_time::Duration::from_millis(700);
    /// So many new movies do not wait for a quiet moment.
    const URGENT: usize = 800;

    fn loaded(&mut self, movies: usize) {
        if movies > 0 {
            self.loaded += movies;
            self.last = Some(web_time::Instant::now());
        }
    }

    fn is_due(&self, now: web_time::Instant) -> bool {
        self.loaded >= Self::URGENT
            || (self.loaded >= Self::WORTH_IT
                && self
                    .last
                    .is_some_and(|last| now.duration_since(last) >= Self::QUIET))
    }
}

impl<'gc> Library<'gc> {
    pub fn empty() -> Self {
        Self {
            movie_libraries: MovieLibraries::new(),
            first_exporters: Avm1PropertyMap::new(),
            device_fonts: Default::default(),
            global_fonts: Default::default(),
            font_lookup_cache: Default::default(),
            font_sort_cache: Default::default(),
            default_font_names: Default::default(),
            default_font_cache: Default::default(),
            avm2_class_registry: Default::default(),
            in_progress_imports: Vec::new(),
            import_cache: ImportCache::default(),
            cleanup: Cleanup::default(),
            small_text: Default::default(),
        }
    }

    /// The pictures small text is drawn with. (OpenHero patch.)
    pub fn small_text(&self) -> &crate::font::SmallText {
        &self.small_text
    }

    /// Marks `url_key` as actively importing. Returns `false` if it is already
    /// on the active import stack (cycle detected).
    pub fn begin_import(&mut self, url_key: &str) -> bool {
        if self.in_progress_imports.iter().any(|u| u == url_key) {
            return false;
        }
        self.in_progress_imports.push(url_key.to_string());
        true
    }

    /// Whether the import begun last is part of another one.
    pub fn is_nested_import(&self) -> bool {
        self.in_progress_imports.len() > 1
    }

    pub fn import_cache(&self) -> &ImportCache {
        &self.import_cache
    }

    pub fn import_cache_mut(&mut self) -> &mut ImportCache {
        &mut self.import_cache
    }

    pub fn end_import(&mut self, url_key: &str) {
        if let Some(pos) = self.in_progress_imports.iter().rposition(|u| u == url_key) {
            self.in_progress_imports.remove(pos);
        }
    }

    pub fn library_for_movie(&self, movie: SwfMovie<'gc>) -> Option<&MovieLibrary<'gc>> {
        self.movie_libraries.get(movie)
    }

    /// Search a movie's explicit `ImportAssets`/`ImportAssets2` chain (BFS) for
    /// an exported symbol before falling back to global library search (FA-17).
    pub fn instantiate_by_export_name_in_imports(
        &self,
        origin: SwfMovie<'gc>,
        export_name: &WStr,
        mc: &Mutation<'gc>,
    ) -> Option<DisplayObject<'gc>> {
        let mut queue = std::collections::VecDeque::new();
        let mut visited: Vec<SwfMovie<'gc>> = vec![origin];
        if let Some(lib) = self.movie_libraries.get(origin) {
            for &imp in lib.imported_movies() {
                if !visited.iter().any(|v| SwfMovie::ptr_eq(v, &imp)) {
                    visited.push(imp);
                    queue.push_back(imp);
                }
            }
        }
        while let Some(movie) = queue.pop_front() {
            if let Some(lib) = self.movie_libraries.get(movie) {
                if lib.character_by_export_name(export_name).is_some() {
                    return lib.instantiate_by_export_name(export_name, mc);
                }
                for &imp in lib.imported_movies() {
                    if !visited.iter().any(|v| SwfMovie::ptr_eq(v, &imp)) {
                        visited.push(imp);
                        queue.push_back(imp);
                    }
                }
            }
        }
        None
    }

    /// Search all loaded movie libraries for an exported symbol name and
    /// instantiate it. Scaleform GFx allows dynamically loaded child SWFs to
    /// `attachMovie` symbols exported by shared library SWFs (such as
    /// `ConversionSlotAltBG` in `bwaui_slot.swf` or `mapFilterOption`).
    /// The first movie to have exported the name provides it.
    pub fn instantiate_by_export_name_any(
        &self,
        export_name: &WStr,
        mc: &Mutation<'gc>,
    ) -> Option<DisplayObject<'gc>> {
        let movie = *self.first_exporters.get(export_name, false)?;
        self.movie_libraries
            .get(movie)?
            .instantiate_by_export_name(export_name, mc)
    }

    /// Registers an export name for a character of `movie`.
    pub fn register_export(
        &mut self,
        movie: SwfMovie<'gc>,
        id: CharacterId,
        export_name: AvmString<'gc>,
    ) {
        if self
            .library_for_movie_mut(movie)
            .register_export(id, export_name)
            && !self.first_exporters.contains_key(export_name, false)
        {
            self.first_exporters.insert(export_name, movie, false);
        }
    }

    pub fn library_for_movie_mut(&mut self, movie: SwfMovie<'gc>) -> &mut MovieLibrary<'gc> {
        self.movie_libraries.get_or_insert_mut(movie)
    }

    pub fn known_movies(&self, mc: &Mutation<'gc>) -> impl Iterator<Item = SwfMovie<'gc>> {
        self.movie_libraries.known_movies(mc)
    }

    /// See [`MovieLibraries::settle`]. (OpenHero patch.)
    pub(crate) fn settle(&mut self, mc: &Mutation<'gc>) {
        let new = self.movie_libraries.settle(mc);
        self.cleanup.loaded(new);
    }

    /// Whether the player should free the movies nothing uses now, rather than
    /// in its own time. If so, the movies that load from now on count for the
    /// next time, because this cleanup may not get to them. (OpenHero patch.)
    pub(crate) fn begin_cleanup(&mut self) -> bool {
        let due = self.cleanup.is_due(web_time::Instant::now());
        if due {
            self.cleanup = Cleanup::default();
        }
        due
    }

    /// Notes that the player has just freed what nothing uses. (OpenHero patch.)
    pub(crate) fn cleaned_up(&mut self) {
        let (freed, left) = self.movie_libraries.forget_freed();
        if freed > 0 {
            tracing::info!("Movies no window uses any more: {freed} freed, {left} kept");
        }
    }

    /// Returns the default Font implementations behind the built in names (ie `_sans`)
    pub fn default_font(
        &mut self,
        name: DefaultFont,
        is_bold: bool,
        is_italic: bool,
        ui: &dyn UiBackend,
        renderer: &mut dyn RenderBackend,
        gc_context: &Mutation<'gc>,
    ) -> Vec<Font<'gc>> {
        // Can't use entry api here as we want to use self for `load_device_font`.
        // Cache the value as this will be looked up a lot, and font lookup by name can be expensive if lots of fonts exist.
        if let Some(cache) = self.default_font_cache.get(&(name, is_bold, is_italic)) {
            return cache.clone();
        }

        let mut result = vec![];
        // First try to find any exactly matching fonts.
        for name in self.default_font_names.entry(name).or_default().clone() {
            let query = FontQuery::new(FontType::Device, name, is_bold, is_italic);
            if let Some(font) = self.get_or_load_exact_device_font(&query, ui, renderer, gc_context)
            {
                result.push(font);
                break; // TODO: Return multiple fonts when it's needed.
            }
        }

        // Nothing found, try a compatible font.
        if result.is_empty() {
            for name in self.default_font_names.entry(name).or_default().clone() {
                let query = FontQuery::new(FontType::Device, name, is_bold, is_italic);
                if let Some(font) = self.device_fonts.find(&query) {
                    result.push(font);
                    break; // TODO: Return multiple fonts when it's needed.
                }
            }
        }

        self.default_font_cache
            .insert((name, is_bold, is_italic), result.clone());
        result
    }

    /// Returns the device font exactly matching the requested options.
    fn get_or_load_exact_device_font(
        &mut self,
        query: &FontQuery,
        ui: &dyn UiBackend,
        renderer: &mut dyn RenderBackend,
        gc_context: &Mutation<'gc>,
    ) -> Option<Font<'gc>> {
        // If we have the exact matching font already, use that
        // TODO: We should instead ask each font if it matches a given name. Partial matches are allowed, and fonts may have any amount of names.
        if let Some(font) = self.device_fonts.get(query) {
            return Some(font);
        }

        // We don't have this font already. Did we ask for it before?
        let new_request = self.font_lookup_cache.insert(query.clone());
        if new_request {
            // First time asking for this font, see if our backend can provide anything relevant
            ui.load_device_font(query, &mut |definition| {
                self.register_device_font(gc_context, renderer, definition)
            });

            // Check again. A backend may or may not have provided some new fonts,
            // and they may or may not be relevant to the one we're asking for.
            if let Some(font) = self.device_fonts.get(query) {
                return Some(font);
            }

            let name = &query.name;
            let is_bold = query.is_bold;
            let is_italic = query.is_italic;
            tracing::warn!("Unknown device font \"{name}\" (bold: {is_bold}, italic: {is_italic})");
        }

        None
    }

    /// Returns the device font compatible with the requested options.
    pub fn get_or_load_device_font(
        &mut self,
        name: &str,
        is_bold: bool,
        is_italic: bool,
        ui: &dyn UiBackend,
        renderer: &mut dyn RenderBackend,
        gc_context: &Mutation<'gc>,
    ) -> Option<Font<'gc>> {
        let query = FontQuery::new(FontType::Device, name.to_owned(), is_bold, is_italic);

        // Try to find an exactly matching font.
        if let Some(font) = self.get_or_load_exact_device_font(&query, ui, renderer, gc_context) {
            return Some(font);
        }

        // Fallback: Try to find an existing font to re-use instead of giving up.
        self.device_fonts.find(&query)
    }

    fn sort_device_fonts(
        &mut self,
        query: &FontQuery,
        ui: &dyn UiBackend,
        renderer: &mut dyn RenderBackend,
        gc_context: &Mutation<'gc>,
    ) -> Vec<Font<'gc>> {
        // First, ask the backend to sort the fonts for us.
        let fonts = ui.sort_device_fonts(query, &mut |definition| {
            self.register_device_font(gc_context, renderer, definition)
        });

        let fonts: Vec<Font<'gc>> = fonts
            .iter()
            .filter_map(|font_query| self.device_fonts.get(font_query))
            .collect();

        if !fonts.is_empty() {
            return fonts;
        }

        // When the backend failed (or doesn't support sorting fonts), fall back
        // to loading one font only without sorting.
        let font = self.get_or_load_device_font(
            &query.name,
            query.is_bold,
            query.is_italic,
            ui,
            renderer,
            gc_context,
        );
        font.map(|font| vec![font]).unwrap_or_default()
    }

    pub fn get_or_sort_device_fonts(
        &mut self,
        name: &str,
        is_bold: bool,
        is_italic: bool,
        ui: &dyn UiBackend,
        renderer: &mut dyn RenderBackend,
        gc_context: &Mutation<'gc>,
    ) -> Vec<Font<'gc>> {
        // TODO We should be able to return a &Vec here, but (1) the borrow
        //   checker is too strict and doesn't allow if branching, and
        //   (2) there's no way to insert a value and get a reference to
        //   it at the same time.
        let query = FontQuery::new(FontType::Device, name.to_owned(), is_bold, is_italic);
        if let Some(fonts) = self.font_sort_cache.get(&query) {
            return fonts.clone();
        }

        let fonts = self.sort_device_fonts(&query, ui, renderer, gc_context);
        self.font_sort_cache.insert(query, fonts.clone());
        fonts
    }

    pub fn set_default_font(&mut self, font: DefaultFont, names: Vec<String>) {
        self.default_font_names.insert(font, names);
        self.default_font_cache.clear();
    }

    /// Register all pre-parsed device fonts from a shared [`SwfFontCache`] (AS-02).
    pub fn register_swf_font_cache(
        &mut self,
        gc_context: &Mutation<'gc>,
        renderer: &mut dyn RenderBackend,
        cache: &crate::font::SwfFontCache,
    ) -> usize {
        let mut count = 0;
        for cached in cache.fonts() {
            let font = Font::from_cached_swf(gc_context, renderer, cached, FontType::Device);
            self.device_fonts.register(font);
            count += 1;
        }
        self.default_font_cache.clear();
        count
    }

    pub fn register_device_font(
        &mut self,
        gc_context: &Mutation<'gc>,
        renderer: &mut dyn RenderBackend,
        definition: FontDefinition<'_>,
    ) {
        match definition {
            FontDefinition::SwfTag(tag, encoding) => {
                let font =
                    Font::from_swf_tag(gc_context, renderer, tag, encoding, FontType::Device);
                let name = font.descriptor().name().to_owned();
                let is_bold = font.descriptor().bold();
                let is_italic = font.descriptor().italic();
                tracing::debug!(
                    "Loaded new device font \"{name}\" (bold: {is_bold}, italic: {is_italic}) from swf tag"
                );
                self.device_fonts.register(font);
            }
            FontDefinition::FontFile {
                name,
                is_bold,
                is_italic,
                data,
                index,
            } => {
                let descriptor = FontDescriptor::from_parts(&name, is_bold, is_italic);
                if let Ok(font) =
                    Font::from_font_file(gc_context, descriptor, data, index, FontType::Device)
                {
                    let name = font.descriptor().name().to_owned();
                    tracing::debug!(
                        "Loaded new device font \"{name}\" (bold: {is_bold}, italic: {is_italic}) from file"
                    );
                    self.device_fonts.register(font);
                } else {
                    tracing::warn!("Failed to load device font from file");
                }
            }
            FontDefinition::ExternalRenderer {
                name,
                is_bold,
                is_italic,
                font_renderer,
            } => {
                let descriptor = FontDescriptor::from_parts(&name, is_bold, is_italic);
                let font = Font::from_renderer(gc_context, descriptor, font_renderer);
                tracing::debug!(
                    "Loaded new externally rendered font \"{name}\" (bold: {is_bold}, italic: {is_italic})"
                );
                self.device_fonts.register(font);
            }
        }
        self.default_font_cache.clear();
    }

    /// Find a font by its name and parameters.
    pub fn get_embedded_font_by_name(
        &self,
        name: &str,
        font_type: FontType,
        is_bold: bool,
        is_italic: bool,
        movie: Option<SwfMovie<'gc>>,
    ) -> Option<Font<'gc>> {
        let query = FontQuery::new(font_type, name.to_owned(), is_bold, is_italic);
        if let Some(font) = self.global_fonts.find(&query) {
            return Some(font);
        }
        if let Some(movie) = movie
            && let Some(library) = self.library_for_movie(movie)
        {
            if let Some((_, font)) = library.character_by_export_name(&WString::from_utf8(name)) {
                // Exporting a font seems to override font lookup completely.
                return if let Character::Font(font) = font {
                    Some(font)
                } else {
                    None
                };
            }
            if let Some(font) = library.fonts.find(&query) {
                return Some(font);
            }
        }
        None
    }

    pub fn global_fonts(&self) -> Vec<Font<'gc>> {
        self.global_fonts.all()
    }

    pub fn register_global_font(&mut self, font: Font<'gc>) {
        self.global_fonts.register(font);
    }

    /// Get the AVM2 class registry.
    pub fn avm2_class_registry(&self) -> &Avm2ClassRegistry<'gc> {
        &self.avm2_class_registry
    }

    /// Mutate the AVM2 class registry.
    pub fn avm2_class_registry_mut(&mut self) -> &mut Avm2ClassRegistry<'gc> {
        &mut self.avm2_class_registry
    }

    /// Evicts cached font resources that haven't been used, across all device
    /// fonts. Meant to be called once per rendered frame.
    pub fn sweep_font_caches(&self) {
        self.small_text.next_frame();
        for font in self.device_fonts.iter_all() {
            font.sweep_caches();
        }
    }
}

#[derive(Collect, Default)]
#[collect(no_drop)]
struct FontMap<'gc>(FnvHashMap<FontQuery, Font<'gc>>);

impl<'gc> FontMap<'gc> {
    pub fn register(&mut self, font: Font<'gc>) {
        self.register_with_descriptor(font, font.descriptor());
    }

    pub fn register_with_descriptor(&mut self, font: Font<'gc>, descriptor: &FontDescriptor) {
        self.0
            .entry(FontQuery::from_descriptor(font.font_type(), descriptor))
            .or_insert(font);
    }

    pub fn get(&self, font_query: &FontQuery) -> Option<Font<'gc>> {
        self.0.get(font_query).copied()
    }

    pub fn find(&self, font_query: &FontQuery) -> Option<Font<'gc>> {
        // The order here is specific, and tested in `tests/swfs/fonts/embed_matching/fallback_preferences`

        // Exact match
        if let Some(font) = self.get(font_query) {
            return Some(font);
        }

        let is_italic = font_query.is_italic;
        let is_bold = font_query.is_bold;

        let mut fallback_query = font_query.clone();
        if is_italic ^ is_bold {
            // If one is set (but not both), then try upgrading to bold italic...
            fallback_query.is_bold = true;
            fallback_query.is_italic = true;
            if let Some(font) = self.get(&fallback_query) {
                return Some(font);
            }

            // and then downgrading to regular
            fallback_query.is_bold = false;
            fallback_query.is_italic = false;
            if let Some(font) = self.get(&fallback_query) {
                return Some(font);
            }

            // and then finally whichever one we don't have set
            fallback_query.is_bold = !is_bold;
            fallback_query.is_italic = !is_italic;
            if let Some(font) = self.get(&fallback_query) {
                return Some(font);
            }
        } else {
            // We don't have an exact match and we were either looking for regular or bold-italic

            if is_italic && is_bold {
                // Do we have regular? (unless we already looked for it)
                fallback_query.is_bold = false;
                fallback_query.is_italic = false;
                if let Some(font) = self.get(&fallback_query) {
                    return Some(font);
                }
            }

            // Do we have bold?
            fallback_query.is_bold = true;
            fallback_query.is_italic = false;
            if let Some(font) = self.get(&fallback_query) {
                return Some(font);
            }

            // Do we have italic?
            fallback_query.is_bold = false;
            fallback_query.is_italic = true;
            if let Some(font) = self.get(&fallback_query) {
                return Some(font);
            }

            if !is_bold && !is_italic {
                // Do we have bold italic? (unless we already looked for it)
                fallback_query.is_bold = true;
                fallback_query.is_italic = true;
                if let Some(font) = self.get(&fallback_query) {
                    return Some(font);
                }
            }
        }

        None
    }

    pub fn all(&self) -> Vec<Font<'gc>> {
        self.0.values().copied().collect()
    }

    pub fn iter_all(&self) -> impl Iterator<Item = Font<'gc>> {
        self.0.values().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window may open while the player still frees what others left behind.
    #[test]
    fn movies_that_load_during_a_cleanup_count_for_the_next_one() {
        let mut library = Library::empty();
        library.cleanup.loaded(Cleanup::URGENT);
        assert!(library.begin_cleanup());
        assert!(!library.begin_cleanup(), "nothing has loaded since");
        library.cleanup.loaded(Cleanup::URGENT);
        library.cleaned_up();
        assert!(library.begin_cleanup());
    }
}
