//! Polls a local Ollama server (`GET /api/ps`) and shows every loaded model as an agent.
//!
//! Plain HTTP/1.1 over `std::net::TcpStream` (no extra crates). An unreachable server just means
//! no agents; there are no alerts.
use super::short;
use office_core::model::{AgentKind, AgentState};
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::Sender;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const READ_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_BODY: usize = 256 * 1024;
const MAX_RAW: usize = MAX_BODY + 16 * 1024;
const DEFAULT_PORT: u16 = 11434;

/// One model listed by `/api/ps`.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedModel {
    pub name: String,
    pub activity: String,
}

impl LoadedModel {
    fn agent_id(&self) -> String {
        format!("ol:{}", paths::sanitize_id(&self.name))
    }
}

pub fn spawn(cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let target = std::env::var("OLLAMA_HOST").ok().filter(|h| !h.trim().is_empty()).unwrap_or_else(|| cfg.ollama.url.clone());
    let Some((host, port)) = parse_host(&target) else {
        // Unsupported (e.g. https) or malformed address: stay silent.
        return Ok(());
    };
    let mut poller = Poller::default();
    std::thread::Builder::new().name("ollama".into()).spawn(move || loop {
        let models = fetch_ps(&host, port).and_then(|body| parse_ps(&body));
        for e in poller.step(models) {
            if tx.send(e).is_err() {
                return;
            }
        }
        std::thread::sleep(POLL);
    })?;
    Ok(())
}

fn ev(kind: EventKind) -> Event {
    Event::now(SourceKind::Ollama, kind)
}

/// Tracks which models were announced so vanished ones can be retired.
#[derive(Default)]
pub struct Poller {
    seen: HashSet<String>,
}

impl Poller {
    /// `None` = server unreachable / bad answer: everything previously seen leaves.
    pub fn step(&mut self, models: Option<Vec<LoadedModel>>) -> Vec<Event> {
        let mut out = Vec::new();
        let models = models.unwrap_or_default();
        let mut now_ids = HashSet::new();
        for m in &models {
            let id = m.agent_id();
            now_ids.insert(id.clone());
            if self.seen.insert(id.clone()) {
                out.push(ev(EventKind::AgentSeen {
                    id: id.clone(),
                    kind: AgentKind::Ollama,
                    label: Some(format!("ol·{}", short(&m.name, 24))),
                    parent: None,
                    cwd: None,
                    role: None,
                    model: Some(m.name.clone()),
                    slot: None,
                    pid: None,
                    resume_id: None,
                }));
            }
            out.push(ev(EventKind::State { id, state: AgentState::Idle, activity: Some(m.activity.clone()) }));
        }
        let gone: Vec<String> = self.seen.iter().filter(|id| !now_ids.contains(*id)).cloned().collect();
        for id in gone {
            self.seen.remove(&id);
            out.push(ev(EventKind::Gone { id }));
        }
        out
    }
}

/// Parse `host:port`, `http://host:port[/path]`, `host`, `[::1]:port`. Only plain http.
pub fn parse_host(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    let rest = match s.split_once("://") {
        Some((scheme, rest)) => {
            if !scheme.eq_ignore_ascii_case("http") {
                return None;
            }
            rest
        }
        None => s,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    if let Some(v6) = authority.strip_prefix('[') {
        let (host, tail) = v6.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => DEFAULT_PORT,
            None => return None,
        };
        return (!host.is_empty()).then(|| (host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => Some((host.to_string(), port.parse().ok()?)),
        Some(_) => None,
        None => Some((authority.to_string(), DEFAULT_PORT)),
    }
}

fn fetch_ps(host: &str, port: u16) -> Option<Vec<u8>> {
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(READ_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(READ_TIMEOUT)).ok()?;
    let host_header = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let req = format!("GET /api/ps HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nUser-Agent: agent-office\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_RAW {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    parse_http_response(&raw)
}

/// Body of a 200 response (Content-Length or chunked), capped at 256 KiB.
pub fn parse_http_response(raw: &[u8]) -> Option<Vec<u8>> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status = lines.next()?;
    if status.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let mut chunked = false;
    let mut length: Option<usize> = None;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if k == "content-length" {
            length = v.parse().ok();
        }
    }
    if chunked {
        return decode_chunked(body);
    }
    let end = length.map_or(body.len(), |n| n.min(body.len()));
    Some(body[..end.min(MAX_BODY)].to_vec())
}

fn decode_chunked(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = body.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&body[..eol]).ok()?;
        let size = usize::from_str_radix(size_line.split(';').next()?.trim(), 16).ok()?;
        body = &body[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        if body.len() < size {
            // Truncated stream: keep what arrived.
            out.extend_from_slice(body);
            out.truncate(MAX_BODY);
            return Some(out);
        }
        out.extend_from_slice(&body[..size]);
        if out.len() >= MAX_BODY {
            out.truncate(MAX_BODY);
            return Some(out);
        }
        body = body.get(size + 2..).unwrap_or(&[]);
    }
}

/// Pure parser for the `/api/ps` JSON body.
pub fn parse_ps(body: &[u8]) -> Option<Vec<LoadedModel>> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let models = v.get("models")?.as_array()?;
    let mut out = Vec::new();
    for m in models {
        let name = m.get("name").and_then(Value::as_str).or_else(|| m.get("model").and_then(Value::as_str)).filter(|n| !n.is_empty());
        let Some(name) = name else { continue };
        let name = short(name, 80);
        let details = m.get("details");
        let detail = |k: &str| details.and_then(|d| d.get(k)).and_then(Value::as_str).filter(|s| !s.is_empty());
        let mut parts = vec!["loaded".to_string()];
        let params = detail("parameter_size");
        let quant = detail("quantization_level");
        if params.is_some() || quant.is_some() {
            parts.push([params, quant].into_iter().flatten().collect::<Vec<_>>().join(" "));
        }
        let gb = |k: &str| m.get(k).and_then(Value::as_u64).filter(|b| *b > 0).map(|b| b as f64 / 1e9);
        if let Some(g) = gb("size_vram") {
            parts.push(format!("{g:.1} GB VRAM"));
        } else if let Some(g) = gb("size") {
            parts.push(format!("{g:.1} GB RAM"));
        }
        out.push(LoadedModel { name, activity: parts.join(" · ") });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = r#"{"models":[{"name":"llama3:8b","model":"llama3:8b","size":6000000000,"size_vram":5100000000,"expires_at":"x","details":{"parameter_size":"7B","quantization_level":"Q4_K_M"}},{"name":"tiny","size":2000000000,"size_vram":0}]}"#;

    #[test]
    fn parses_ps() {
        let m = parse_ps(PS.as_bytes()).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].name, "llama3:8b");
        assert_eq!(m[0].activity, "loaded · 7B Q4_K_M · 5.1 GB VRAM");
        assert_eq!(m[1].activity, "loaded · 2.0 GB RAM");
        assert_eq!(parse_ps(br#"{"models":[]}"#).unwrap(), vec![]);
        assert!(parse_ps(b"nope").is_none());
        assert!(parse_ps(br#"{"x":1}"#).is_none());
    }

    #[test]
    fn host_forms() {
        assert_eq!(parse_host("127.0.0.1:11434"), Some(("127.0.0.1".into(), 11434)));
        assert_eq!(parse_host("http://box:1234/"), Some(("box".into(), 1234)));
        assert_eq!(parse_host("localhost"), Some(("localhost".into(), 11434)));
        assert_eq!(parse_host("http://[::1]:99"), Some(("::1".into(), 99)));
        assert_eq!(parse_host("https://x:1"), None);
        assert_eq!(parse_host(""), None);
        assert_eq!(parse_host("host:notaport"), None);
    }

    #[test]
    fn http_content_length_and_chunked() {
        let cl = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", PS.len(), PS);
        assert_eq!(parse_http_response(cl.as_bytes()).unwrap(), PS.as_bytes());
        let (a, b) = PS.split_at(20);
        let ch = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n", a.len(), a, b.len(), b);
        assert_eq!(parse_http_response(ch.as_bytes()).unwrap(), PS.as_bytes());
        assert!(parse_http_response(b"HTTP/1.1 404 Not Found\r\n\r\n").is_none());
        assert!(parse_http_response(b"garbage").is_none());
    }

    #[test]
    fn poller_announces_and_retires() {
        let mut p = Poller::default();
        let evs = p.step(parse_ps(PS.as_bytes()));
        assert_eq!(evs.len(), 4); // 2x (seen + state)
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, kind: AgentKind::Ollama, label: Some(l), .. } if id == "ol:llama3_8b" && l == "ol·llama3:8b"));
        // Same list again: states only.
        let evs = p.step(parse_ps(PS.as_bytes()));
        assert_eq!(evs.len(), 2);
        // One model unloads.
        let one = parse_ps(br#"{"models":[{"name":"tiny"}]}"#);
        let evs = p.step(one);
        assert!(evs.iter().any(|e| matches!(&e.kind, EventKind::Gone { id } if id == "ol:llama3_8b")));
        // Server down: the rest leaves, silently.
        let evs = p.step(None);
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0].kind, EventKind::Gone { id } if id == "ol:tiny"));
        assert!(p.step(None).is_empty());
    }
}
