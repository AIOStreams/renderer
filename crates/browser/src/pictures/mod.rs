mod copies;
mod decode;
mod freshness;

use crate::net::{Client, Order, Pool, Request};
use crate::threads::PICTURES;
use crate::trace::section;
use copies::Copies;
use decode::{decode, fit};
use document::Picture;
use freshness::Freshness;
use image::{DynamicImage, ImageReader, RgbaImage};
use paint::{Blur, Pixels};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const UNUSED_BUDGET: usize = 32 << 20;
/// Past this, a downloaded file is worth decoding once more to store it smaller.
const LARGE_FILE: usize = 600 << 10;
const FOLDER: &str = "pictures";
const FRESHNESS: &str = "http";

/// A picture the page can show, by the name the renderer has for it.
pub struct Loaded {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

enum Source {
    File,
    /// What the page drew on a canvas, which can't be read again.
    Drawn(Arc<Vec<u8>>),
    /// What the display draws on a canvas itself.
    #[cfg(feature = "libass")]
    Surface,
}

struct Entry {
    name: String,
    size: (u32, u32),
    source: Source,
    /// By the key of their blur. Those still being decoded have nothing.
    decodes: HashMap<u64, Option<Pixels>>,
}

#[derive(Default)]
struct Store {
    keys: HashMap<String, u64>,
    entries: HashMap<u64, Entry>,
    next_key: u64,
    /// What has been decoded and not drawn since, the oldest first: its key, blur and bytes.
    unused: VecDeque<(u64, u64, usize)>,
    /// Those the page has been given, which the document reads itself.
    svgs: HashSet<String>,
}

impl Store {
    fn keep(&mut self, key: u64, blur: u64, pixels: Pixels) {
        let Some(entry) = self.entries.get_mut(&key) else {
            return;
        };
        self.unused.retain(|one| (one.0, one.1) != (key, blur));
        self.unused.push_back((key, blur, pixels.rgba.len()));
        entry.decodes.insert(blur, Some(pixels));
        let mut held: usize = self.unused.iter().map(|one| one.2).sum();
        // What left the page before it was drawn would be held for good.
        while held > UNUSED_BUDGET && self.unused.len() > 1 {
            let (key, blur, bytes) = self.unused.pop_front().unwrap();
            held -= bytes;
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.decodes.remove(&blur);
            }
        }
    }

    fn add(&mut self, name: &str, size: (u32, u32), source: Source) {
        if self.keys.contains_key(name) {
            return;
        }
        self.next_key += 1;
        self.keys.insert(name.into(), self.next_key);
        let entry = Entry {
            name: name.into(),
            size,
            source,
            decodes: HashMap::new(),
        };
        self.entries.insert(self.next_key, entry);
    }

    fn forget(&mut self, name: &str) {
        self.svgs.remove(name);
        if let Some(key) = self.keys.remove(name) {
            self.entries.remove(&key);
            self.unused.retain(|one| one.0 != key);
        }
    }

    fn loaded(&self) -> HashSet<String> {
        let names = self.keys.keys().chain(&self.svgs);
        names
            .filter_map(|name| Some(base_of(name.strip_prefix(FOLDER)?).to_string()))
            .collect()
    }
}

struct Kept {
    file: Vec<u8>,
    name: String,
    freshness: Freshness,
}

/// Pictures live on disk. One is decoded when it is first drawn, at the size it is drawn at, and again
/// if the GPU has let go of it since.
#[derive(Clone)]
pub struct Pictures {
    store: Arc<Mutex<Store>>,
    cache: Arc<PathBuf>,
    client: Client,
    fetches: Pool,
    /// What needs only the disk, which never waits behind a download.
    files: Pool,
    decodes: Pool,
    copies: Copies,
    canvases: Arc<Mutex<HashMap<u32, String>>>,
    /// In device pixels, as nothing is drawn larger.
    screen: (u32, u32),
}

fn name_for(of: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    format!("{FOLDER}/{:016x}", hasher.finish())
}

impl Pictures {
    pub fn new(cache: &Path, disk_budget: u64, screen: (u32, u32), client: Client) -> Self {
        let pictures = Self {
            store: Default::default(),
            cache: Arc::new(cache.into()),
            client,
            // Newest first: what was asked for last is on screen, what came before was scrolled past.
            fetches: Pool::new("pictures", 4, PICTURES, Order::Newest),
            files: Pool::new("picture files", 2, PICTURES, Order::Newest),
            decodes: Pool::new("decoder", 2, PICTURES, Order::Newest),
            copies: Copies::new(),
            canvases: Default::default(),
            screen,
        };
        let folder = cache.join(FOLDER);
        let _ = std::fs::create_dir_all(&folder);
        pictures.decodes.run(move || prune(&folder, disk_budget));
        pictures
    }

    /// Lets go of what was decoded and not drawn since.
    pub fn trim(&self) {
        let mut store = self.store.lock().unwrap();
        for (key, blur, _) in std::mem::take(&mut store.unused) {
            if let Some(entry) = store.entries.get_mut(&key) {
                entry.decodes.remove(&blur);
            }
        }
    }

    /// Fetches a picture unless a fresh one is on disk.
    pub fn fetch(&self, url: String, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.files.run(move || {
            let name = name_for(&url);
            match this.kept(&name) {
                Some(kept) if kept.freshness.is_fresh() => done(this.know(kept.name, &kept.file)),
                kept => {
                    let again = this.clone();
                    this.fetches
                        .run(move || done(again.download(url, name, kept)));
                }
            }
        });
    }

    /// Deletes what is on disk. What this run has loaded stays to be decoded from, and is fetched
    /// anew when next asked for.
    pub fn clear(&self) {
        let loaded = self.store.lock().unwrap().loaded();
        let folder = self.cache.join(FOLDER);
        self.files.run(move || {
            for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = file.file_name();
                let name = name.to_string_lossy();
                let is_freshness = name.ends_with(&format!(".{FRESHNESS}"));
                if is_freshness || !loaded.contains(base_of(&name)) {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        });
    }

    pub fn recall(&self, name: String, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.files.run(move || {
            let file = std::fs::read(this.cache.join(&name)).ok();
            done(file.and_then(|file| this.know(name, &file)));
        });
    }

    fn kept(&self, name: &str) -> Option<Kept> {
        let (file, stored) = [name.to_string(), format!("{name}.svg")]
            .into_iter()
            .find_map(|stored| Some((std::fs::read(self.cache.join(&stored)).ok()?, stored)))?;
        Some(Kept {
            file,
            name: stored,
            freshness: Freshness::read(&self.freshness_of(name)),
        })
    }

    fn freshness_of(&self, name: &str) -> PathBuf {
        self.cache.join(format!("{name}.{FRESHNESS}"))
    }

    fn download(&self, url: String, name: String, kept: Option<Kept>) -> Option<Loaded> {
        let conditions = kept.as_ref().map(|k| k.freshness.conditions());
        let answer = section(c"download", || {
            self.client.send(&Request {
                method: "GET".into(),
                url,
                headers: format!(
                    "accept: image/webp,image/png,image/jpeg,*/*;q=0.5\n{}",
                    conditions.unwrap_or_default()
                ),
                body: Vec::new(),
            })
        });
        match (answer, kept) {
            (Ok(answer), Some(kept)) if answer.status == 304 => {
                Freshness::of(&answer.headers, Some(kept.freshness))
                    .write(&self.freshness_of(&name));
                self.know(kept.name, &kept.file)
            }
            (Ok(answer), kept) if answer.status == 200 && !answer.body.is_empty() => {
                if kept.is_some() {
                    self.delete(&name);
                }
                let (file, stored) = self.write(name.clone(), answer.body)?;
                Freshness::of(&answer.headers, None).write(&self.freshness_of(&name));
                self.know(stored, &file)
            }
            // Offline, what was kept still shows.
            (_, kept) => kept.and_then(|kept| self.know(kept.name, &kept.file)),
        }
    }

    /// Its copies at other sizes go too, or they would be drawn in its place.
    fn delete(&self, name: &str) {
        let mut store = self.store.lock().unwrap();
        store.forget(name);
        store.forget(&format!("{name}.svg"));
        drop(store);
        let Some(base) = name.strip_prefix(FOLDER).map(base_of) else {
            return;
        };
        for file in std::fs::read_dir(self.cache.join(FOLDER))
            .into_iter()
            .flatten()
            .flatten()
        {
            if base_of(&file.file_name().to_string_lossy()) == base {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// Takes a file the page has.
    pub fn take_file(&self, file: Vec<u8>, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.files.run(move || {
            let written = this.write(name_for(&file), file);
            done(written.and_then(|(file, name)| this.know(name, &file)));
        });
    }

    /// Kept as it is stored, which may be smaller.
    fn write(&self, name: String, file: Vec<u8>) -> Option<(Vec<u8>, String)> {
        let head = String::from_utf8_lossy(&file[..file.len().min(300)]);
        let is_svg = head.contains("<svg") || head.starts_with("<?xml");
        let name = if is_svg { format!("{name}.svg") } else { name };
        let file = match !is_svg && file.len() > LARGE_FILE {
            true => section(c"fit", || fit(&file, self.screen)).unwrap_or(file),
            false => file,
        };
        std::fs::write(self.cache.join(&name), &file).ok()?;
        Some((file, name))
    }

    fn know(&self, name: String, file: &[u8]) -> Option<Loaded> {
        let (width, height) = if name.ends_with(".svg") {
            self.store.lock().unwrap().svgs.insert(name.clone());
            // What a browser gives one that doesn't say.
            (300, 150)
        } else {
            let size = size_of_file(file)?;
            self.store.lock().unwrap().add(&name, size, Source::File);
            size
        };
        Some(Loaded {
            name,
            width,
            height,
        })
    }

    /// Names what is on a canvas now, in place of what was there before.
    pub fn take_canvas(&self, node: u32, size: (u32, u32), rgba: Vec<u8>) -> String {
        self.name_canvas(node, size, Source::Drawn(Arc::new(rgba)))
            .0
    }

    /// Names a canvas that the display draws on, with the key it knows the picture by.
    #[cfg(feature = "libass")]
    pub fn take_surface(&self, node: u32, size: (u32, u32)) -> (String, u64) {
        self.name_canvas(node, size, Source::Surface)
    }

    fn name_canvas(&self, node: u32, size: (u32, u32), source: Source) -> (String, u64) {
        let mut store = self.store.lock().unwrap();
        let name = format!("canvas/{node}/{}", store.next_key);
        store.add(&name, size, source);
        let key = store.keys[&name];
        if let Some(old) = self.canvases.lock().unwrap().insert(node, name.clone())
            && let Some(key) = store.keys.remove(&old)
        {
            store.entries.remove(&key);
        }
        (name, key)
    }

    /// Decodes a picture for the page to read, at most `widest` across.
    pub fn open(
        &self,
        name: &str,
        widest: u32,
        done: impl FnOnce(Option<RgbaImage>) + Send + 'static,
    ) {
        let path = self.cache.join(name);
        self.decodes.run(move || {
            let picture = std::fs::read(path)
                .ok()
                .and_then(|f| image::load_from_memory(&f).ok());
            let picture = picture.map(|p| {
                if p.width() > widest {
                    p.thumbnail(widest, u32::MAX)
                } else {
                    p
                }
            });
            done(picture.map(DynamicImage::into_rgba8));
        });
    }

    pub fn prepare(&self, name: &str, size: (u32, u32), done: impl FnOnce() + Send + 'static) {
        let key = self.store.lock().unwrap().keys.get(name).copied();
        match key {
            Some(key) => self.decode_soon(key, name, size, Blur::NONE, done),
            None => done(),
        }
    }

    fn decode_soon(
        &self,
        key: u64,
        name: &str,
        size: (u32, u32),
        blur: Blur,
        done: impl FnOnce() + Send + 'static,
    ) {
        let path = self.cache.join(name);
        let (store, copies) = (self.store.clone(), self.copies.clone());
        self.decodes.run(move || {
            // Without pixels it would be asked for on every frame.
            let decoded = section(c"decode", || decode(&path, size, blur, &copies));
            let pixels = decoded.unwrap_or_else(|| Pixels::clear(size));
            store.lock().unwrap().keep(key, blur.key(), pixels);
            done();
        });
    }

    pub fn picture(&self, name: &str) -> Option<Picture> {
        let store = self.store.lock().unwrap();
        let key = *store.keys.get(name)?;
        let (width, height) = store.entries.get(&key)?.size;
        Some(Picture { key, width, height })
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        if name.starts_with(FOLDER) {
            std::fs::read(self.cache.join(name)).ok()
        } else {
            None
        }
    }
}

impl paint::Pictures for Pictures {
    fn take(&self, key: u64, size: (u32, u32), blur: Blur) -> Option<Pixels> {
        let mut store = self.store.lock().unwrap();
        let entry = store.entries.get_mut(&key)?;
        #[cfg(feature = "libass")]
        if let Source::Surface = entry.source {
            return None;
        }
        if let Source::Drawn(rgba) = &entry.source {
            let is_opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            return Some(Pixels {
                width: entry.size.0,
                height: entry.size.1,
                rgba: rgba.to_vec(),
                opaque: is_opaque,
            });
        }
        let look = blur.key();
        if let Some(decoded) = entry.decodes.get_mut(&look) {
            let pixels = decoded.take()?;
            entry.decodes.remove(&look);
            store.unused.retain(|one| (one.0, one.1) != (key, look));
            return Some(pixels);
        }
        entry.decodes.insert(look, None);
        let name = entry.name.clone();
        drop(store);
        self.decode_soon(key, &name, size, blur, || ());
        None
    }
}

fn base_of(name: &str) -> &str {
    let name = name.trim_start_matches('/');
    name.split('.').next().unwrap_or(name)
}

fn size_of_file(file: &[u8]) -> Option<(u32, u32)> {
    let reader = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok()
}

/// Deletes the oldest files past the budget.
fn prune(folder: &Path, budget: u64) {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let about = file.metadata().ok()?;
            Some((about.modified().ok()?, about.len(), file.path()))
        })
        .collect();
    files.sort();
    let mut held: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, path) in files {
        if held <= budget {
            return;
        }
        held -= size;
        let _ = std::fs::remove_file(path);
    }
}
