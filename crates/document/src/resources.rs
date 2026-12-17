use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use std::sync::Arc;

/// A picture the host decodes when it is drawn, so the document only knows its size.
#[derive(Clone, Copy)]
pub struct Picture {
    pub key: u64,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    /// What `patches/blitz.patch` takes for a picture's file.
    fn stand_in(self) -> Vec<u8> {
        let mut out = b"HOSTIMG\0".to_vec();
        out.extend(self.width.to_le_bytes());
        out.extend(self.height.to_le_bytes());
        out.extend(self.key.to_le_bytes());
        out
    }
}

/// Where the page's files come from, by their path.
pub trait Resources: Send + Sync {
    fn picture(&self, name: &str) -> Option<Picture>;
    fn read(&self, name: &str) -> Option<Vec<u8>>;
}

pub(crate) struct Provider(pub Arc<dyn Resources>);

impl NetProvider for Provider {
    fn fetch(&self, _document: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let name = request.url.path().trim_start_matches('/');
        let file = if request.url.scheme() == "data" {
            contents(&url)
        } else {
            let picture = self.0.picture(name);
            picture.map_or_else(|| self.0.read(name), |p| Some(p.stand_in()))
        };
        match file {
            Some(file) => handler.bytes(url, Bytes::from(file)),
            None => handler.error(url, format!("no {name}")),
        }
    }
}

fn contents(url: &str) -> Option<Vec<u8>> {
    let (contents, _) = data_url::DataUrl::process(url).ok()?.decode_to_vec().ok()?;
    Some(contents)
}
