//! HTTPS ridotto all'osso: una richiesta per connessione, con limiti di misura, tempo e numero.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::api::{Reply, Request, Server};

const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_OPEN: usize = 64;
const DEADLINE: Duration = Duration::from_secs(30);

fn read_request(s: &mut impl Read, from: SocketAddr, start: Instant) -> Result<Request, u16> {
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
    let mut more = |buf: &mut Vec<u8>| match s.read(&mut chunk) {
        Ok(n) if n > 0 && start.elapsed() < DEADLINE => {
            buf.extend_from_slice(&chunk[..n]);
            Ok(())
        }
        _ => Err(408u16),
    };
    let (mut r, length, head) = loop {
        more(&mut buf)?;
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut p = httparse::Request::new(&mut headers);
        if let httparse::Status::Complete(head) = p.parse(&buf).map_err(|_| 400u16)? {
            let header = |name: &str| p.headers.iter().find(|h| h.name.eq_ignore_ascii_case(name)).and_then(|h| std::str::from_utf8(h.value).ok());
            if header("Transfer-Encoding").is_some() {
                return Err(411);
            }
            let length = header("Content-Length").map_or(Ok(0), |l| l.trim().parse::<usize>()).map_err(|_| 400u16)?;
            let r = Request {
                method: p.method.unwrap_or("").to_owned(),
                path: p.path.unwrap_or("/").to_owned(),
                token: header("Authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("").trim().to_owned(),
                body: Vec::new(),
                from: from.ip().to_canonical(),
            };
            break (r, length, head);
        }
        if buf.len() > MAX_HEAD {
            return Err(431);
        }
    };
    if length > MAX_BODY {
        return Err(413);
    }
    let mut body = buf.split_off(head);
    while body.len() < length {
        more(&mut body)?;
    }
    body.truncate(length);
    r.body = body;
    // Il programma mette il gettone nel contenuto: WinHTTP manda le intestazioni prima che si possa
    // controllare il certificato.
    if r.token.is_empty() {
        #[derive(serde::Deserialize)]
        struct Inside {
            token: String,
        }
        r.token = serde_json::from_slice::<Inside>(&r.body).map(|i| i.token).unwrap_or_default();
    }
    Ok(r)
}

fn write_reply(s: &mut impl Write, r: &Reply) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'\r\n\r\n",
        r.status,
        r.kind,
        r.body.len()
    );
    s.write_all(head.as_bytes())?;
    s.write_all(&r.body)?;
    s.flush()
}

fn serve(tcp: TcpStream, from: SocketAddr, tls: Arc<ServerConfig>, server: &Server) -> Option<()> {
    let start = Instant::now();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut s = StreamOwned::new(ServerConnection::new(tls).ok()?, tcp);
    let reply = match read_request(&mut s, from, start) {
        Ok(r) => server.answer(&r),
        Err(status) => Reply { status, kind: "application/json", body: b"{\"error\":\"Richiesta non valida\"}".to_vec() },
    };
    write_reply(&mut s, &reply).ok()?;
    s.conn.send_close_notify();
    s.flush().ok()
}

pub fn run(listener: TcpListener, tls: ServerConfig, server: Server) {
    let (tls, server, open) = (Arc::new(tls), Arc::new(server), Arc::new(AtomicUsize::new(0)));
    /// Libera il posto anche se il thread va in panico.
    struct Place(Arc<AtomicUsize>);
    impl Drop for Place {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    loop {
        let Ok((tcp, from)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let place = Place(open.clone());
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            continue;
        }
        let (tls, server) = (tls.clone(), server.clone());
        let _ = std::thread::Builder::new().spawn(move || {
            let _place = place;
            serve(tcp, from, tls, &server);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Request, u16> {
        read_request(&mut text.as_bytes(), "[::ffff:10.0.0.5]:1".parse().unwrap(), Instant::now())
    }

    #[test]
    fn richieste() {
        let r = read("POST /api/x HTTP/1.1\r\nauthorization: Bearer abc\r\ncontent-length: 4\r\n\r\nciao!").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.token.as_str(), r.body.as_slice()), ("POST", "/api/x", "abc", &b"ciao"[..]));
        assert_eq!(r.from.to_string(), "10.0.0.5");
        assert_eq!(read("POST / HTTP/1.1\r\nContent-Length: 17\r\n\r\n{\"token\":\"xyz\"}  ").unwrap().token, "xyz");
        let status = |t: &str| read(t).err();
        assert_eq!(status("GET / HTTP/1.1\r\nContent-Length: 5\r\n\r\nab"), Some(408));
        assert_eq!(status("GET / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n"), Some(413));
        assert_eq!(status("GET / HTTP/1.1\r\nContent-Length: -1\r\n\r\n"), Some(400));
        assert_eq!(status("GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), Some(411));
        assert_eq!(status(&format!("GET / HTTP/1.1\r\nX: {}", "a".repeat(20_000))), Some(431));
        assert_eq!(status("boh\r\n\r\n"), Some(400));
    }
}
