//! HTTP/1.1 mínimo sobre `std::net`, para el servidor y la prueba de carga. Alcanza para un
//! prototipo local: un hilo por conexión, cuerpo por `Content-Length`, respuestas que se cierran
//! al terminar y eventos del servidor (`text/event-stream`).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Lee un pedido. El cuerpo puede ser grande (un PDF): se lee entero, hasta `max` bytes.
pub fn read_request(stream: &mut TcpStream, max: usize) -> Result<Request, String> {
    let mut r = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let mut parts = line.split_whitespace();
    let method = parts.next().ok_or("pedido vacío")?.to_string();
    let target = parts.next().ok_or("sin ruta")?.to_string();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        r.read_line(&mut h).map_err(|e| e.to_string())?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().map_err(|_| "Content-Length inválido")?;
        }
    }
    if length > max {
        return Err(format!("cuerpo de {length} bytes (máximo {max})"));
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).map_err(|e| e.to_string())?;
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), decode(v))).collect();
    Ok(Request { method, path: path.to_string(), query, body })
}

/// `%20` y `+` en un parámetro.
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(b[i + 1]), hex(b[i + 2])) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body));
}

pub fn json(stream: &mut TcpStream, status: u16, value: &impl serde::Serialize) {
    respond(stream, status, "application/json; charset=utf-8", &serde_json::to_vec(value).unwrap_or_default());
}

/// Abre una respuesta de eventos del servidor; después se escribe con [`sse`].
pub fn start_sse(stream: &mut TcpStream) -> bool {
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").is_ok()
}

/// Un evento; `false` si el cliente se fue.
pub fn sse(stream: &mut TcpStream, data: &str) -> bool {
    stream.write_all(format!("data: {data}\n\n").as_bytes()).and_then(|_| stream.flush()).is_ok()
}

/// Un pedido como cliente: devuelve el estado y el cuerpo entero (hasta que el servidor cierra).
pub fn call(addr: &str, method: &str, path: &str, body: &[u8], mut on_line: impl FnMut(&str)) -> Result<(u16, Vec<u8>), String> {
    let mut s = TcpStream::connect(addr).map_err(|e| format!("{addr}: {e}"))?;
    let head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut status = String::new();
    r.read_line(&mut status).map_err(|e| e.to_string())?;
    let code = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).map_err(|e| e.to_string())? == 0 || h.trim_end().is_empty() {
            break;
        }
    }
    let mut body = Vec::new();
    let mut line = String::new();
    while r.read_line(&mut line).map_err(|e| e.to_string())? > 0 {
        if let Some(d) = line.trim_end().strip_prefix("data: ") {
            on_line(d);
        }
        body.extend(line.as_bytes());
        line.clear();
    }
    Ok((code, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(decode("balance%20anual+2026.pdf"), "balance anual 2026.pdf");
        assert_eq!(decode("100%"), "100%");
    }
}
