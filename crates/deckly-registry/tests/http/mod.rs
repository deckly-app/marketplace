//! A fixture host on a loopback port and a client for it. Plain HTTP/1.1,
//! one request per connection, `GET` only.
#![allow(dead_code)]

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_LINE: u64 = 8 * 1024;

/// Serves the files of a folder as they are at each request, so a test can
/// change the folder between requests.
pub struct Server {
    pub addr: SocketAddr,
    pub requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(site: &Path) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread = {
            let (site, stop, requests) = (site.to_path_buf(), stop.clone(), requests.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        let _ = answer(&site, stream, &requests);
                    }
                }
            })
        };
        Self {
            addr,
            requests,
            stop,
            thread: Some(thread),
        }
    }

    /// Every path asked for since the last call.
    pub fn take_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the accept loop. If that fails, as when the system is out of
        // ports, waiting for the thread would hide the failure in a hang.
        let woken = TcpStream::connect_timeout(&self.addr, TIMEOUT).is_ok();
        if let Some(thread) = self.thread.take().filter(|_| woken) {
            let _ = thread.join();
        }
    }
}

fn answer(site: &Path, stream: TcpStream, requests: &Mutex<Vec<String>>) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.by_ref().take(MAX_LINE).read_line(&mut request)?;
    loop {
        let mut header = String::new();
        reader.by_ref().take(MAX_LINE).read_line(&mut header)?;
        if header.trim_end().is_empty() {
            break;
        }
    }
    let mut parts = request.split(' ');
    let body = match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) => {
            requests.lock().unwrap().push(target.to_string());
            file(site, target)
        }
        _ => None,
    };
    let mut stream = stream;
    match body {
        Some(body) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
                 Connection: close\r\n\r\n",
                body.len()
            )?;
            stream.write_all(&body)?;
        }
        None => write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?,
    }
    stream.flush()
}

/// Only plain relative paths below the site; never a hidden file, such as
/// one that is still being written.
fn file(site: &Path, target: &str) -> Option<Vec<u8>> {
    let path = target.strip_prefix('/')?;
    let plain = path
        .split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains('\\'));
    if !plain {
        return None;
    }
    let path: PathBuf = site.join(path);
    std::fs::metadata(&path).ok()?.is_file().then_some(())?;
    std::fs::read(path).ok()
}

/// Asks the host for `path`, past every cache. `Ok(None)` when the host says
/// that there is no such file. The body is read as the caller reads it.
pub fn get(addr: SocketAddr, path: &str) -> Result<Option<impl Read + use<>>, String> {
    let fail = |e: io::Error| format!("{path}: {e}");
    let mut stream = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(fail)?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(fail)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
    write!(
        stream,
        "GET /{path} HTTP/1.1\r\nHost: {addr}\r\nCache-Control: no-cache\r\n\
         Connection: close\r\n\r\n"
    )
    .map_err(fail)?;
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader
        .by_ref()
        .take(MAX_LINE)
        .read_line(&mut status)
        .map_err(fail)?;
    let mut length = None;
    loop {
        let mut header = String::new();
        reader
            .by_ref()
            .take(MAX_LINE)
            .read_line(&mut header)
            .map_err(fail)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<u64>().ok();
        }
    }
    match status.split(' ').nth(1) {
        Some("200") => {
            let length = length.ok_or_else(|| format!("{path}: no length"))?;
            Ok(Some(reader.take(length)))
        }
        Some("404") => Ok(None),
        _ => Err(format!("{path}: {}", status.trim_end())),
    }
}

/// The whole file, at most `max` bytes and one more.
pub fn fetch(addr: SocketAddr, path: &str, max: u64) -> Result<Vec<u8>, String> {
    let body = get(addr, path)?.ok_or_else(|| format!("{path}: not found"))?;
    let mut bytes = Vec::new();
    body.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(bytes)
}
