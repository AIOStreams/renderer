use crate::Files;
use std::path::{Component, Path, PathBuf};

pub struct Folder(pub PathBuf);

impl Files for Folder {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let path = Path::new(path);
        let is_inside = path.components().all(|c| matches!(c, Component::Normal(_)));
        is_inside.then(|| std::fs::read(self.0.join(path)).ok())?
    }
}
