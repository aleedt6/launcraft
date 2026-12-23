#![allow(dead_code)]

pub mod fixture;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone)]
struct Route {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
}

#[derive(Default)]
struct State {
    routes: HashMap<(String, String), Route>,
    log: Vec<LoggedRequest>,
}

#[derive(Clone, Debug)]
pub struct LoggedRequest {
    pub method: String,
    pub target: String,
    pub body: Vec<u8>,
}

impl LoggedRequest {
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or(&self.target)
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[derive(Clone)]
pub struct FakeServer {
    base: String,
    state: Arc<Mutex<State>>,
}

impl FakeServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let state = Arc::new(Mutex::new(State::default()));
        let accept_state = Arc::clone(&state);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = Arc::clone(&accept_state);
                tokio::spawn(async move {
                    handle(stream, state).await;
                });
            }
        });
        Self {
            base: format!("http://{address}"),
            state,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn set(
        &self,
        method: &str,
        path: &str,
        status: u16,
        body: impl Into<Vec<u8>>,
        content_type: &'static str,
    ) {
        self.state.lock().expect("state").routes.insert(
            (method.to_owned(), path.to_owned()),
            Route {
                status,
                body: body.into(),
                content_type,
            },
        );
    }

    pub fn route_json(&self, method: &str, path: &str, value: &serde_json::Value) {
        self.set(
            method,
            path,
            200,
            serde_json::to_vec(&value).expect("json"),
            "application/json",
        );
    }

    pub fn route_status_json(
        &self,
        method: &str,
        path: &str,
        status: u16,
        value: &serde_json::Value,
    ) {
        self.set(
            method,
            path,
            status,
            serde_json::to_vec(&value).expect("json"),
            "application/json",
        );
    }

    pub fn requests(&self) -> Vec<LoggedRequest> {
        self.state.lock().expect("state").log.clone()
    }

    pub fn requests_to(&self, method: &str, path: &str) -> Vec<LoggedRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.method == method && request.path() == path)
            .collect()
    }
}

async fn handle(mut stream: tokio::net::TcpStream, state: Arc<Mutex<State>>) {
    let Some((head, mut body)) = read_request(&mut stream).await else {
        return;
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or("/").to_owned();
    let content_length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if body.len() < content_length {
        let mut rest = vec![0u8; content_length - body.len()];
        if stream.read_exact(&mut rest).await.is_ok() {
            body.extend_from_slice(&rest);
        }
    }
    let path = target.split('?').next().unwrap_or("/").to_owned();
    let response = {
        let mut guard = state.lock().expect("state");
        guard.log.push(LoggedRequest {
            method: method.clone(),
            target,
            body,
        });
        guard.routes.get(&(method, path)).cloned()
    };
    let Some(route) = response else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"message\":\"not found\"}")
            .await;
        let _ = stream.shutdown().await;
        return;
    };
    let head = format!(
        "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        route.status,
        route.content_type,
        route.body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&route.body).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buffer = vec![0u8; 16384];
    let mut read = 0;
    loop {
        if read == buffer.len() {
            return None;
        }
        let count = stream.read(&mut buffer[read..]).await.ok()?;
        if count == 0 {
            return None;
        }
        read += count;
        if let Some(position) = buffer[..read]
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
        {
            let end = position + 4;
            let head = String::from_utf8_lossy(&buffer[..end]).to_string();
            let body = buffer[end..read].to_vec();
            return Some((head, body));
        }
    }
}
