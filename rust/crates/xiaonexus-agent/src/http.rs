//! Bounded single-request HTTP/1 transport for loopback and the private LAN UI.
use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub local: SocketAddr,
    pub peer: SocketAddr,
    pub tls: bool,
}
impl Request {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map(String::as_str)
            .unwrap_or_default()
    }
    pub fn protected(&self) -> bool {
        self.tls || self.peer.ip().is_loopback()
    }
}
pub struct Response {
    pub code: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Response {
    pub fn text(code: u16, text: &str) -> Self {
        Self {
            code,
            headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        }
    }
    pub fn json(value: serde_json::Value) -> Self {
        Self {
            code: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }
    pub fn empty() -> Self {
        Self::text(204, "")
    }
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out,"HTTP/1.1 {} Response\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n",self.code,self.body.len())?;
        for (k, v) in &self.headers {
            if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid response header",
                ));
            }
            write!(out, "{k}: {v}\r\n")?;
        }
        out.write_all(b"\r\n")?;
        out.write_all(&self.body)?;
        out.flush()
    }
}
pub fn decode(
    stream: &mut impl Read,
    local: SocketAddr,
    peer: SocketAddr,
    tls: bool,
) -> io::Result<Request> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP request");
    let mut reader = BufReader::new(stream);
    let mut first = Vec::new();
    (&mut reader).take(8193).read_until(b'\n', &mut first)?;
    if first.len() > 8192 || !first.ends_with(b"\r\n") {
        return Err(invalid());
    }
    let first = std::str::from_utf8(&first).map_err(|_| invalid())?;
    let parts: Vec<_> = first.trim_end().split(' ').collect();
    if parts.len() != 3
        || !matches!(parts[0], "GET" | "POST" | "HEAD")
        || !parts[1].starts_with('/')
        || parts[1].contains(['\r', '\n', '#'])
        || !matches!(parts[2], "HTTP/1.1" | "HTTP/1.0")
    {
        return Err(invalid());
    }
    let method = parts[0].to_string();
    let path = parts[1].to_string();
    let mut headers = BTreeMap::new();
    let mut size = first.len();
    loop {
        let mut line = Vec::new();
        (&mut reader).take(16385).read_until(b'\n', &mut line)?;
        size += line.len();
        if size > 16384 || !line.ends_with(b"\r\n") {
            return Err(invalid());
        }
        if line == b"\r\n" {
            break;
        }
        let line = std::str::from_utf8(&line).map_err(|_| invalid())?;
        let (k, v) = line
            .trim_end_matches("\r\n")
            .split_once(':')
            .ok_or_else(invalid)?;
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || v.chars().any(|c| c.is_control() && c != '\t')
        {
            return Err(invalid());
        }
        if headers
            .insert(k.to_ascii_lowercase(), v.trim().to_string())
            .is_some()
        {
            return Err(invalid());
        }
    }
    if !headers.contains_key("host") || headers.contains_key("transfer-encoding") {
        return Err(invalid());
    }
    let length = headers
        .get("content-length")
        .map(|v| {
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            v.parse::<usize>().map_err(|_| invalid())
        })
        .transpose()?
        .unwrap_or(0);
    if length > 8192 {
        return Err(invalid());
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request {
        method,
        path,
        headers,
        body,
        local,
        peer,
        tls,
    })
}
pub type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;
fn serve_stream<S: Read + Write>(
    mut stream: S,
    local: SocketAddr,
    peer: SocketAddr,
    tls: bool,
    handler: &Handler,
) {
    let response = match decode(&mut stream, local, peer, tls) {
        Ok(request) => handler(request),
        Err(_) => Response::text(400, "invalid request"),
    };
    let _ = response.write(&mut stream);
}
pub fn listen(
    address: &str,
    handler: Handler,
    tls: Option<Arc<rustls::ServerConfig>>,
    stop: Arc<AtomicBool>,
) -> io::Result<thread::JoinHandle<()>> {
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    let count = Arc::new(AtomicUsize::new(0));
    Ok(thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, peer)) => {
                    if count.fetch_add(1, Ordering::AcqRel) >= 16 {
                        count.fetch_sub(1, Ordering::AcqRel);
                        continue;
                    }
                    let handler = handler.clone();
                    let tls = tls.clone();
                    let count = count.clone();
                    thread::spawn(move || {
                        struct Active(Arc<AtomicUsize>);
                        impl Drop for Active {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        let _active = Active(count);
                        let Ok(local) = stream.local_addr() else {
                            return;
                        };
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                        if let Some(tls) = tls {
                            if let Ok(connection) = rustls::ServerConnection::new(tls) {
                                serve_stream(
                                    rustls::StreamOwned::new(connection, stream),
                                    local,
                                    peer,
                                    true,
                                    &handler,
                                );
                            }
                        } else {
                            serve_stream(stream, local, peer, false, &handler);
                        }
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(30))
                }
                Err(_) => break,
            }
        }
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parse(raw: &[u8]) -> io::Result<Request> {
        decode(
            &mut &raw[..],
            "127.0.0.1:18765".parse().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
            false,
        )
    }
    #[test]
    fn framing_rejects_ambiguous_headers_and_oversized_bodies() {
        assert!(parse(
            b"POST /v1/query HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{}"
        )
        .is_ok());
        for raw in [
            b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\nContent-Length: 1\r\n\r\nx"
                .as_slice(),
            b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 8193\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: a\r\n x: y\r\n\r\n",
        ] {
            assert!(parse(raw).is_err());
        }
    }
}
