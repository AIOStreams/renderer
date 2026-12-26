use data_url::DataUrl;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const HLS: &str = "application/vnd.apple.mpegurl";
/// Pieces kept for a player that asks again, and for the one it asks for next.
const KEPT: usize = 5;
const SLOW_MS: u128 = 2500;
static TOLD: AtomicU32 = AtomicU32::new(0);

/// Gets an address: its status and body.
pub type Fetch = Arc<dyn Fn(&str) -> Result<(u16, Vec<u8>), String> + Send + Sync>;

pub struct Part {
    pub url: String,
    /// What the fragments' track is numbered instead, so that two files' fragments can share one.
    pub track: Option<u32>,
}

pub enum Content {
    Bytes(Vec<u8>),
    /// Fetched when asked for, and joined.
    Parts(Vec<Part>),
}

pub struct File {
    pub name: String,
    pub kind: String,
    pub content: Content,
}

type Piece = Arc<OnceLock<Result<Arc<Vec<u8>>, u16>>>;

#[derive(Default)]
struct Served {
    folder: String,
    files: Vec<File>,
    pieces: Mutex<Vec<(usize, Piece)>>,
}

/// The TV's player opens only what it can fetch, so a `data:` address or a set of files is served on 127.0.0.1, the
/// last alone.
pub struct Loopback {
    port: u16,
    served: Arc<Mutex<Arc<Served>>>,
    count: u32,
}

impl Loopback {
    pub fn open(fetch: Fetch) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let served = Arc::new(Mutex::new(Arc::new(Served::default())));
        let serving = served.clone();
        std::thread::Builder::new()
            .name("loopback".into())
            .spawn(move || {
                for client in listener.incoming().flatten() {
                    let (served, fetch) = (serving.lock().unwrap().clone(), fetch.clone());
                    // A piece takes a while to fetch, and a player asks for sound and picture at once.
                    let _ = std::thread::Builder::new()
                        .name("loopback-answer".into())
                        .spawn(move || {
                            if let Err(error) = answer(client, &served, &fetch) {
                                log::warn!("loopback: {error}");
                            }
                        });
                }
            })?;
        Ok(Self {
            port,
            served,
            count: 0,
        })
    }

    pub fn playable(&mut self, url: &str) -> String {
        let Ok(data) = DataUrl::process(url) else {
            return url.into();
        };
        let Ok((body, _)) = data.decode_to_vec() else {
            return url.into();
        };
        let kind = data.mime_type().to_string();
        let kind = kind.split(';').next().unwrap_or_default().to_string();
        // Players know a playlist by its name.
        let name = if kind == HLS { "index.m3u8" } else { "index" }.to_string();
        let content = Content::Bytes(body);
        self.serve(vec![File {
            name: name.clone(),
            kind,
            content,
        }]) + &name
    }

    /// The address of the folder the files are in.
    pub fn serve(&mut self, files: Vec<File>) -> String {
        self.count += 1;
        TOLD.store(0, Ordering::Relaxed);
        let folder = format!("/{}/", self.count);
        let address = format!("http://127.0.0.1:{}{folder}", self.port);
        *self.served.lock().unwrap() = Arc::new(Served {
            folder,
            files,
            pieces: Mutex::default(),
        });
        address
    }
}

fn answer(client: TcpStream, served: &Arc<Served>, fetch: &Fetch) -> std::io::Result<()> {
    let mut reader = BufReader::new(&client);
    let mut asked = String::new();
    reader.read_line(&mut asked)?;
    // Closing with some of the request unread resets the connection, answer and all.
    let mut range = None;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_string());
        }
        line.clear();
    }
    let mut words = asked.split_whitespace();
    let (method, path) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    let name = path
        .strip_prefix(&*served.folder)
        .filter(|_| !served.folder.is_empty());
    let Some(index) = name.and_then(|name| served.files.iter().position(|f| f.name == name)) else {
        return refuse(&client, 404);
    };
    let file = &served.files[index];
    let piece;
    let body: &[u8] = match &file.content {
        Content::Bytes(bytes) => bytes,
        Content::Parts(_) => {
            piece = piece_of(served, index, fetch);
            if matches!(served.files.get(index + 1), Some(f) if matches!(f.content, Content::Parts(_)))
            {
                let (served, fetch) = (served.clone(), fetch.clone());
                let _ = std::thread::Builder::new()
                    .name("loopback-ahead".into())
                    .spawn(move || piece_of(&served, index + 1, &fetch));
            }
            match piece.get() {
                Some(Ok(bytes)) => bytes,
                Some(Err(status)) => return refuse(&client, *status),
                None => return refuse(&client, 502),
            }
        }
    };
    let part = range.and_then(|range| part_of(&range, body.len()));
    let (status, extra, body) = match part {
        Some((from, to)) => (
            "206 Partial Content",
            format!("Content-Range: bytes {from}-{to}/{}\r\n", body.len()),
            &body[from..=to],
        ),
        None => ("200 OK", String::new(), body),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
        file.kind,
        body.len()
    );
    let mut client = &client;
    client.write_all(head.as_bytes())?;
    if method != "HEAD" {
        client.write_all(body)?;
    }
    Ok(())
}

fn refuse(mut client: &TcpStream, status: u16) -> std::io::Result<()> {
    client.write_all(
        format!("HTTP/1.1 {status} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
}

/// `bytes=5-9`, `bytes=5-` or `bytes=-5`, as its first and last byte.
fn part_of(range: &str, length: usize) -> Option<(usize, usize)> {
    let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
    let last = length.checked_sub(1)?;
    let (from, to) = match (from.parse::<usize>().ok(), to.parse::<usize>().ok()) {
        (Some(from), Some(to)) => (from, to.min(last)),
        (Some(from), None) if to.is_empty() => (from, last),
        (None, Some(count)) if from.is_empty() && count > 0 => (length.saturating_sub(count), last),
        _ => return None,
    };
    (from <= to).then_some((from, to))
}

fn piece_of(served: &Served, index: usize, fetch: &Fetch) -> Piece {
    let piece = {
        let mut pieces = served.pieces.lock().unwrap();
        // One that failed is asked for again.
        pieces.retain(|(_, piece)| !matches!(piece.get(), Some(Err(_))));
        match pieces.iter().find(|(i, _)| *i == index) {
            Some((_, piece)) => piece.clone(),
            None => {
                let piece = Piece::default();
                pieces.push((index, piece.clone()));
                if pieces.len() > KEPT {
                    pieces.remove(0);
                }
                piece
            }
        }
    };
    piece.get_or_init(|| join(&served.files[index], fetch).map(Arc::new));
    piece
}

fn join(file: &File, fetch: &Fetch) -> Result<Vec<u8>, u16> {
    let Content::Parts(parts) = &file.content else {
        return Err(404);
    };
    let mut joined = Vec::new();
    for part in parts {
        let started = Instant::now();
        let mut answer = fetch(&part.url);
        if !matches!(answer, Ok((200 | 206, _))) {
            log::warn!("loopback: {} once: {}", file.name, told(&answer));
            answer = fetch(&part.url);
        }
        let took = started.elapsed().as_millis();
        // The first few and the slow ones, so that a long video doesn't fill the log.
        if TOLD.fetch_add(1, Ordering::Relaxed) < 6 || took > SLOW_MS {
            log::info!("loopback: {} {} {took} ms", file.name, told(&answer));
        }
        let (status, mut body) = answer.map_err(|_| 502u16)?;
        if !matches!(status, 200 | 206) {
            return Err(status);
        }
        if let Some(track) = part.track {
            renumber(&mut body, track);
        }
        joined.append(&mut body);
    }
    Ok(joined)
}

fn told(answer: &Result<(u16, Vec<u8>), String>) -> String {
    match answer {
        Ok((status, body)) => format!("{status}, {} bytes", body.len()),
        // Its text could hold the address.
        Err(_) => "no answer".into(),
    }
}

/// Sets the track of every `moof/traf/tfhd` in an MP4 file's fragments.
fn renumber(bytes: &mut [u8], track: u32) {
    let mut at = 0;
    while let Some(head) = bytes.get(at..at + 8) {
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if size < 8 || at + size > bytes.len() {
            return;
        }
        match &head[4..8] {
            b"moof" | b"traf" => renumber(&mut bytes[at + 8..at + size], track),
            b"tfhd" if size >= 16 => {
                bytes[at + 12..at + 16].copy_from_slice(&track.to_be_bytes());
            }
            _ => {}
        }
        at += size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ranges() {
        assert_eq!(part_of("bytes=0-", 10), Some((0, 9)));
        assert_eq!(part_of("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(part_of("bytes=2-99", 10), Some((2, 9)));
        assert_eq!(part_of("bytes=-3", 10), Some((7, 9)));
        assert_eq!(part_of("bytes=10-", 10), None);
        assert_eq!(part_of("bytes=0-", 0), None);
        assert_eq!(part_of("lines=0-", 10), None);
    }

    #[test]
    fn renumbers_fragments_alone() {
        let atom = |kind: &[u8], body: &[u8]| {
            let size = (body.len() as u32 + 8).to_be_bytes();
            [&size[..], kind, body].concat()
        };
        let made = |track: u8| {
            let tfhd = atom(b"tfhd", &[0, 2, 0, 0, 0, 0, 0, track, 9]);
            let moof = atom(b"moof", &atom(b"traf", &tfhd));
            [moof, atom(b"mdat", b"tfhd tfhd tfhd tfhd")].concat()
        };
        let mut bytes = made(1);
        renumber(&mut bytes, 2);
        assert_eq!(bytes, made(2));
    }
}
