use crate::Handle;
use crate::display::{Captured, capture};
use crate::page::with;
use script::Arg;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

/// The page that scripts are sent to, the last to have started.
static PAGE: Mutex<Option<Handle>> = Mutex::new(None);

/// Takes code ending in a zero byte, as `adb forward` doesn't pass on an end of sending. `#capture` answers
/// with the next frame as a PNG.
pub fn listen(handle: Handle) {
    if PAGE.lock().unwrap().replace(handle).is_some() {
        return;
    }
    std::thread::spawn(|| {
        let Ok(port) = TcpListener::bind("127.0.0.1:21480") else {
            return;
        };
        for client in port.incoming().flatten() {
            let Some(code) = read(&client) else {
                continue;
            };
            if code == "#capture" {
                let captured = capture().and_then(|c| c.recv_timeout(Duration::from_secs(5)).ok());
                let _ = (&client).write_all(&captured.flatten().map(png).unwrap_or_default());
                continue;
            }
            let Some(page) = PAGE.lock().unwrap().clone() else {
                continue;
            };
            page.answer(move |script| {
                script.call(c"hostInspect", &[Arg::Text(&code)]);
                let reply = with(|page| std::mem::take(&mut page.reply));
                let _ = (&client).write_all(reply.as_bytes());
            });
        }
    });
}

fn read(client: &TcpStream) -> Option<String> {
    let mut code = Vec::new();
    BufReader::new(client).read_until(0, &mut code).ok()?;
    (code.pop() == Some(0)).then(|| String::from_utf8_lossy(&code).into_owned())
}

fn png((width, height, pixels): Captured) -> Vec<u8> {
    let row = width as usize * 4;
    let mut flipped: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
    for pixel in flipped.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let mut file = std::io::Cursor::new(Vec::new());
    let picture = image::RgbaImage::from_raw(width, height, flipped);
    let _ = picture.map(|p| p.write_to(&mut file, image::ImageFormat::Png));
    file.into_inner()
}
