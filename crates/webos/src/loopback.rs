use data_url::DataUrl;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const HLS: &str = "application/vnd.apple.mpegurl";

#[derive(Default)]
struct Served {
    path: String,
    kind: String,
    body: Vec<u8>,
}

/// The TV's player opens only what it can fetch, so a `data:` address is served on 127.0.0.1, the last alone.
pub struct Loopback {
    port: u16,
    served: Arc<Mutex<Served>>,
    count: u32,
}

impl Loopback {
    pub fn open() -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let served = Arc::new(Mutex::new(Served::default()));
        let serving = served.clone();
        std::thread::Builder::new()
            .name("loopback".into())
            .spawn(move || {
                for client in listener.incoming().flatten() {
                    if let Err(error) = answer(client, &serving) {
                        log::warn!("loopback: {error}");
                    }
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
        self.count += 1;
        // Players know a playlist by its name.
        let extension = if kind == HLS { ".m3u8" } else { "" };
        let path = format!("/{}{extension}", self.count);
        let address = format!("http://127.0.0.1:{}{path}", self.port);
        *self.served.lock().unwrap() = Served { path, kind, body };
        address
    }
}

fn answer(client: TcpStream, served: &Mutex<Served>) -> std::io::Result<()> {
    let mut reader = BufReader::new(&client);
    let mut asked = String::new();
    reader.read_line(&mut asked)?;
    // Closing with some of the request unread resets the connection, answer and all.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let mut words = asked.split_whitespace();
    let (method, path) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    let served = served.lock().unwrap();
    let mut client = &client;
    if path != served.path || served.path.is_empty() {
        return client.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        served.kind,
        served.body.len()
    );
    client.write_all(head.as_bytes())?;
    if method != "HEAD" {
        client.write_all(&served.body)?;
    }
    Ok(())
}
