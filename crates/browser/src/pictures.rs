use crate::net::{Client, Pool, Request};
use document::Picture;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use paint::Pixels;
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// What fetched pictures may take on disk, checked as the app starts.
const DISK_BUDGET: u64 = 256 << 20;
const UNUSED_BUDGET: usize = 32 << 20;
const FOLDER: &str = "pictures";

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
}

struct Entry {
    name: String,
    size: (u32, u32),
    source: Source,
    /// By the bits of their blur. Those still being decoded have nothing.
    decodes: HashMap<u32, Option<Pixels>>,
}

#[derive(Default)]
struct Store {
    keys: HashMap<String, u64>,
    entries: HashMap<u64, Entry>,
    next_key: u64,
    /// What has been decoded and not drawn since, the oldest first: its key, blur and bytes.
    unused: VecDeque<(u64, u32, usize)>,
}

impl Store {
    fn keep(&mut self, key: u64, blur: u32, pixels: Pixels) {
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
}

/// Pictures live on disk. One is decoded when it is first drawn, at the size it is drawn at, and again
/// if the GPU has let go of it since.
#[derive(Clone)]
pub struct Pictures {
    store: Arc<Mutex<Store>>,
    cache: Arc<PathBuf>,
    client: Client,
    fetches: Pool,
    decodes: Pool,
    canvases: Arc<Mutex<HashMap<u32, String>>>,
}

fn name_for(of: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    format!("{FOLDER}/{:016x}", hasher.finish())
}

impl Pictures {
    pub fn new(cache: &Path, client: Client) -> Self {
        let pictures = Self {
            store: Default::default(),
            cache: Arc::new(cache.into()),
            client,
            fetches: Pool::new("pictures", 4),
            decodes: Pool::new("decoder", 2),
            canvases: Default::default(),
        };
        let folder = cache.join(FOLDER);
        let _ = std::fs::create_dir_all(&folder);
        pictures.decodes.run(move || prune(&folder));
        pictures
    }

    /// Fetches a picture unless it is on disk.
    pub fn fetch(&self, url: String, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.fetches.run(move || done(this.find(url)));
    }

    pub fn recall(&self, name: String, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.fetches.run(move || {
            let file = std::fs::read(this.cache.join(&name)).ok();
            done(file.and_then(|file| this.know(name, &file)));
        });
    }

    fn find(&self, url: String) -> Option<Loaded> {
        let name = name_for(&url);
        let kept = [name.clone(), format!("{name}.svg")]
            .into_iter()
            .find_map(|name| Some((std::fs::read(self.cache.join(&name)).ok()?, name)));
        let found = kept.or_else(|| {
            let answer = self.client.send(&Request {
                method: "GET".into(),
                url,
                headers: "accept: image/webp,image/png,image/jpeg,*/*;q=0.5\n".into(),
                body: Vec::new(),
            });
            let answer = answer
                .ok()
                .filter(|r| r.status == 200 && !r.body.is_empty())?;
            let name = self.write(name, &answer.body)?;
            Some((answer.body, name))
        });
        let (file, name) = found?;
        self.know(name, &file)
    }

    /// Takes a file the page has.
    pub fn take_file(&self, file: Vec<u8>, done: impl FnOnce(Option<Loaded>) + Send + 'static) {
        let this = self.clone();
        self.fetches.run(move || {
            let name = this.write(name_for(&file), &file);
            done(name.and_then(|name| this.know(name, &file)));
        });
    }

    fn write(&self, name: String, file: &[u8]) -> Option<String> {
        let head = String::from_utf8_lossy(&file[..file.len().min(300)]);
        let is_svg = head.contains("<svg") || head.starts_with("<?xml");
        let name = if is_svg { format!("{name}.svg") } else { name };
        std::fs::write(self.cache.join(&name), file).ok()?;
        Some(name)
    }

    fn know(&self, name: String, file: &[u8]) -> Option<Loaded> {
        let (width, height) = if name.ends_with(".svg") {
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
        let mut store = self.store.lock().unwrap();
        let name = format!("canvas/{node}/{}", store.next_key);
        store.add(&name, size, Source::Drawn(Arc::new(rgba)));
        if let Some(old) = self.canvases.lock().unwrap().insert(node, name.clone())
            && let Some(key) = store.keys.remove(&old)
        {
            store.entries.remove(&key);
        }
        name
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
            Some(key) => self.decode_soon(key, name, size, 0.0, done),
            None => done(),
        }
    }

    fn decode_soon(
        &self,
        key: u64,
        name: &str,
        size: (u32, u32),
        blur: f32,
        done: impl FnOnce() + Send + 'static,
    ) {
        let path = self.cache.join(name);
        let store = self.store.clone();
        self.decodes.run(move || {
            // Without pixels it would be asked for on every frame.
            let pixels = decode(&path, size, blur).unwrap_or_else(|| Pixels::clear(size));
            store.lock().unwrap().keep(key, blur.to_bits(), pixels);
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
    fn take(&self, key: u64, size: (u32, u32), blur: f32) -> Option<Pixels> {
        let mut store = self.store.lock().unwrap();
        let entry = store.entries.get_mut(&key)?;
        if let Source::Drawn(rgba) = &entry.source {
            let is_opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            return Some(Pixels {
                width: entry.size.0,
                height: entry.size.1,
                rgba: rgba.to_vec(),
                opaque: is_opaque,
            });
        }
        let bits = blur.to_bits();
        if let Some(decoded) = entry.decodes.get_mut(&bits) {
            let pixels = decoded.take()?;
            entry.decodes.remove(&bits);
            store.unused.retain(|one| (one.0, one.1) != (key, bits));
            return Some(pixels);
        }
        entry.decodes.insert(bits, None);
        let name = entry.name.clone();
        drop(store);
        self.decode_soon(key, &name, size, blur, || ());
        None
    }
}

fn size_of_file(file: &[u8]) -> Option<(u32, u32)> {
    let reader = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok()
}

/// A picture at about the size it is drawn at. Copies of much larger ones are kept beside them.
fn decode(path: &Path, (width, height): (u32, u32), blur: f32) -> Option<Pixels> {
    // In steps, as one growing into focus asks for every size on the way.
    let wanted = width.next_multiple_of(64).max(64);
    let height = (height as u64 * wanted as u64 / width.max(1) as u64).max(1) as u32;
    let copy = path.with_added_extension(wanted.to_string());
    let open = |path: &Path| image::load_from_memory(&std::fs::read(path).ok()?).ok();
    let mut picture = match open(&copy) {
        Some(picture) => picture,
        None => open(path)?,
    };
    let whole = picture.width();
    let has_alpha = picture.color().has_alpha();
    if whole as f32 > wanted as f32 * 1.2 {
        picture = picture.thumbnail_exact(wanted, height);
        if whole > wanted * 3 / 2 {
            let _ = std::fs::write(&copy, encode(&picture, has_alpha));
        }
    }
    if blur > 0.0 {
        // A blurred picture has no detail to lose, and a small one blurs in no time.
        let shrink = (blur / 2.0).max(1.0);
        let small = |size: u32| ((size as f32 / shrink) as u32).max(1);
        picture = picture.thumbnail_exact(small(wanted), small(height));
        picture = picture.fast_blur(blur / shrink);
    }
    let mut rgba = picture.into_rgba8();
    let opaque = !has_alpha || premultiply(&mut rgba);
    Some(Pixels {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        opaque,
    })
}

fn encode(picture: &DynamicImage, has_alpha: bool) -> Vec<u8> {
    let mut file = Cursor::new(Vec::new());
    let _ = if has_alpha {
        picture.write_to(&mut file, ImageFormat::Png)
    } else {
        DynamicImage::from(picture.to_rgb8())
            .write_with_encoder(JpegEncoder::new_with_quality(&mut file, 92))
    };
    file.into_inner()
}

/// Says whether nothing in it was see-through.
fn premultiply(picture: &mut RgbaImage) -> bool {
    let mut is_opaque = true;
    for p in picture.pixels_mut() {
        let a = p[3] as u32;
        if a != 255 {
            is_opaque = false;
            for c in &mut p.0[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    is_opaque
}

/// Deletes the oldest files past the budget.
fn prune(folder: &Path) {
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
        if held <= DISK_BUDGET {
            return;
        }
        held -= size;
        let _ = std::fs::remove_file(path);
    }
}
