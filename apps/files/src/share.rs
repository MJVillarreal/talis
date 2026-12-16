//! Sending files to a phone: while the dialog is open, a tiny web server on the local network offers them.

use std::{
    fs,
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    net::{IpAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};

use crate::{i18n::tr, qr};

/// Serves until it is dropped.
pub struct Server {
    pub url: String,
    pub count: usize,
    pub code: [[bool; qr::SIZE]; qr::SIZE],
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Server {
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
}

/// The address of this computer in the local network. Nothing is sent: it only asks which way out.
/// shortcut: with a VPN it may be that of the VPN; offer a choice if it happens.
fn local_ip() -> io::Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("192.0.2.1:80")?;
    Ok(socket.local_addr()?.ip())
}

pub fn start(files: Vec<PathBuf>) -> io::Result<Server> {
    serve(files, local_ip()?)
}

fn serve(files: Vec<PathBuf>, ip: IpAddr) -> io::Result<Server> {
    let listener = TcpListener::bind((ip, 0))?;
    listener.set_nonblocking(true)?;
    // Without it in the address nothing is served: others in the network cannot guess it.
    let token = format!("{:016x}", RandomState::new().hash_one(std::time::SystemTime::now()));
    let url = format!("http://{}/{token}", listener.local_addr()?);
    let code = qr::encode(&url).ok_or_else(|| io::Error::other("address too long"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let server = Server { url, count: files.len(), code, stop: stop.clone() };
    let files = Arc::new(files);
    std::thread::spawn(move || {
        while !stop.load(Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let (files, token, stop) = (files.clone(), token.clone(), stop.clone());
                    std::thread::spawn(move || answer(stream, &files, &token, &stop));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    });
    Ok(server)
}

/// One request: the list of files, one of them, or nothing.
fn answer(mut stream: TcpStream, files: &[PathBuf], token: &str, stop: &AtomicBool) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let read = stream.read(&mut chunk)?;
        if read == 0 || request.len() > 16 * 1024 {
            return Ok(());
        }
        request.extend_from_slice(&chunk[..read]);
    }
    let request = String::from_utf8_lossy(&request);
    let mut words = request.split_whitespace();
    let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let route = path.strip_prefix('/').and_then(|p| p.strip_prefix(token));
    let head = |stream: &mut TcpStream, status: &str, kind: &str, length: u64, extra: &str| {
        write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\nCache-Control: no-store\r\n{extra}\r\n")
    };
    let wanted = route.and_then(|r| r.strip_prefix('/')).and_then(|n| n.parse::<usize>().ok()).and_then(|i| files.get(i));
    match (route, wanted) {
        (_, Some(file)) if !stop.load(Relaxed) => {
            let mut source = fs::File::open(file)?;
            let length = source.metadata()?.len();
            let disposition = format!("Content-Disposition: attachment; filename*=UTF-8''{}\r\n", percent(&name(file)));
            head(&mut stream, "200 OK", "application/octet-stream", length, &disposition)?;
            if method != "HEAD" {
                let mut buffer = vec![0u8; 64 * 1024];
                // Closing the dialog cuts the downloads under way.
                while !stop.load(Relaxed) {
                    let read = source.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    stream.write_all(&buffer[..read])?;
                }
            }
        }
        (Some(""), _) => {
            let page = page(files, token);
            head(&mut stream, "200 OK", "text/html; charset=utf-8", page.len() as u64, "")?;
            stream.write_all(page.as_bytes())?;
        }
        _ => head(&mut stream, "404 Not Found", "text/plain", 0, "")?,
    }
    Ok(())
}

fn name(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn page(files: &[PathBuf], token: &str) -> String {
    let escape = |t: String| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let links: String = files.iter().enumerate().map(|(i, f)| format!("<a href=\"/{token}/{i}\">{}</a>", escape(name(f)))).collect();
    format!(
        "<!DOCTYPE html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Talis Files</title>\
         <style>body{{font:16px system-ui;margin:24px;color-scheme:light dark}}a{{display:block;padding:16px 0;border-bottom:1px solid #8884;word-break:break-all}}</style>\
         <h3>{}</h3>{links}",
        tr("Tap a file to download it", "Toca un archivo para descargarlo")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_only_the_chosen_files_behind_the_token() {
        let file = std::env::temp_dir().join(format!("talis share {}.txt", std::process::id()));
        fs::write(&file, "hello").unwrap();
        let server = serve(vec![file.clone()], IpAddr::from([127, 0, 0, 1])).unwrap();
        let (host, token) = server.url.strip_prefix("http://").unwrap().split_once('/').unwrap();
        let get = |path: String| {
            let mut stream = TcpStream::connect(host).unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\n\r\n").unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        };
        assert!(get(format!("/{token}")).contains("talis share"));
        let download = get(format!("/{token}/0"));
        assert!(download.ends_with("hello") && download.contains("talis%20share"));
        for wrong in ["/".to_owned(), "/0".to_owned(), format!("/{token}/1"), format!("/{token}/../0"), format!("/x{token}/0")] {
            assert!(get(wrong).starts_with("HTTP/1.1 404"));
        }
        fs::remove_file(file).unwrap();
    }
}
