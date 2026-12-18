use crate::server;
use anyhow::{Context, Result};
use axum::body::Bytes;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::{Message, WebSocket};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use dumbtool::events::Event;
use dumbtool::ipc::ResponseData;
use dumbtool::users;
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc, oneshot, watch};

const FRAME_OPEN: u8 = 1;
const FRAME_DATA: u8 = 2;
const FRAME_CLOSE: u8 = 3;
const FRAME_OPEN_OK: u8 = 4;
const FRAME_OPEN_ERR: u8 = 5;

static ACTIVE_CONNECTIONS: LazyLock<RwLock<HashMap<String, Arc<DumbConnection>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

struct StreamEntry {
    device_tx: mpsc::Sender<Bytes>,
    open_tx: Option<oneshot::Sender<std::result::Result<(), String>>>,
}

struct TcpForward {
    port: u16,
    shutdown: watch::Sender<bool>,
}

pub struct DumbConnection {
    name: String,
    connected_at: Instant,
    outbound: mpsc::Sender<Message>,
    streams: Mutex<HashMap<u32, StreamEntry>>,
    next_stream_id: AtomicU32,
    tcp_forward: Mutex<Option<TcpForward>>,
}

impl DumbConnection {
    fn new(name: String, outbound: mpsc::Sender<Message>) -> Self {
        Self {
            name,
            connected_at: Instant::now(),
            outbound,
            streams: Mutex::new(HashMap::new()),
            next_stream_id: AtomicU32::new(1),
            tcp_forward: Mutex::new(None),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn connected_for_secs(&self) -> u64 {
        self.connected_at.elapsed().as_secs()
    }

    async fn send_frame(&self, kind: u8, stream_id: u32, payload: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(5 + payload.len());
        frame.push(kind);
        frame.extend_from_slice(&stream_id.to_be_bytes());
        frame.extend_from_slice(payload);
        self.outbound
            .send(Message::Binary(Bytes::from(frame)))
            .await
            .context("WebSocket connection is no longer writable")
    }

    // Bind only when explicitly requested by dumbtool open-tcp.
    pub async fn open_tcp(self: &Arc<Self>) -> Result<u16> {
        let mut forward = self.tcp_forward.lock().await;
        if let Some(existing) = forward.as_ref() {
            return Ok(existing.port);
        }

        // The port is selected by the OS and is reachable on the server's
        // network interfaces. Restrict it with the host firewall as needed.
        let listener = TcpListener::bind("0.0.0.0:0")
            .await
            .context("binding TCP forward listener")?;
        let port = listener.local_addr()?.port();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let connection = Arc::clone(self);
        tokio::spawn(async move {
            connection.accept_tcp(listener, shutdown_rx).await;
        });

        *forward = Some(TcpForward {
            port,
            shutdown: shutdown_tx,
        });
        Ok(port)
    }

    pub async fn close_tcp(&self) -> Result<Option<u16>> {
        let mut forward = self.tcp_forward.lock().await;
        let Some(existing) = forward.take() else {
            return Ok(None);
        };
        let _ = existing.shutdown.send(true);
        Ok(Some(existing.port))
    }

    pub async fn tcp_port(&self) -> Option<u16> {
        self.tcp_forward.lock().await.as_ref().map(|f| f.port)
    }

    async fn accept_tcp(
        self: Arc<Self>,
        listener: TcpListener,
        mut shutdown: watch::Receiver<bool>,
    ) {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _peer)) => {
                            let connection = Arc::clone(&self);
                            let stream_shutdown = shutdown.clone();
                            tokio::spawn(async move {
                                connection.forward_tcp(stream, stream_shutdown).await;
                            });
                        }
                        Err(error) => {
                            Event::error(
                                &"accepting forwarded TCP connection".into(),
                                &error.to_string(),
                            ).dispatch();
                            break;
                        }
                    }
                }
            }
        }

        // Also clear the published port if accept() fails unexpectedly.
        // When close_tcp() initiated shutdown, its state has already been
        // removed and this is a harmless no-op.
        let _ = self.close_tcp().await;
    }

    async fn forward_tcp(
        self: Arc<Self>,
        stream: TcpStream,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let mut stream_id = self.next_stream_id.fetch_add(1, Ordering::Relaxed);
        if stream_id == 0 {
            stream_id = self.next_stream_id.fetch_add(1, Ordering::Relaxed);
        }

        let mut streams = self.streams.lock().await;
        if streams.len() >= 128 {
            return;
        }
        let (device_tx, mut device_rx) = mpsc::channel::<Bytes>(32);
        let (open_tx, open_rx) = oneshot::channel();
        streams.insert(
            stream_id,
            StreamEntry {
                device_tx,
                open_tx: Some(open_tx),
            },
        );
        drop(streams);

        if self.send_frame(FRAME_OPEN, stream_id, &[]).await.is_err() {
            self.streams.lock().await.remove(&stream_id);
            return;
        }

        let opened = tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(10), open_rx) => result,
            changed = shutdown.changed() => {
                let _ = changed;
                self.streams.lock().await.remove(&stream_id);
                let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
                return;
            }
        };
        match opened {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(reason))) => {
                Event::error(&"opening device-side TCP connection".into(), &reason).dispatch();
                self.streams.lock().await.remove(&stream_id);
                let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
                return;
            }
            _ => {
                self.streams.lock().await.remove(&stream_id);
                let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
                return;
            }
        }

        let (mut tcp_read, mut tcp_write) = stream.into_split();
        let mut buffer = vec![0u8; 16 * 1024];

        loop {
            tokio::select! {
                read_result = tcp_read.read(&mut buffer) => {
                    match read_result {
                        Ok(0) => break,
                        Ok(length) => {
                            if self.send_frame(FRAME_DATA, stream_id, &buffer[..length]).await.is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                data = device_rx.recv() => {
                    match data {
                        Some(data) => {
                            if tcp_write.write_all(&data).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }

        let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
        self.streams.lock().await.remove(&stream_id);
    }

    async fn set_open_result(
        &self,
        stream_id: u32,
        result: std::result::Result<(), String>,
    ) {
        let sender = {
            let mut streams = self.streams.lock().await;
            streams
                .get_mut(&stream_id)
                .and_then(|entry| entry.open_tx.take())
        };
        if let Some(sender) = sender {
            let _ = sender.send(result);
        }
    }

    async fn handle_device_frame(&self, data: Bytes) {
        if data.len() < 5 {
            return;
        }
        let kind = data[0];
        let stream_id = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);

        match kind {
            FRAME_OPEN_OK => self.set_open_result(stream_id, Ok(())).await,
            FRAME_OPEN_ERR => {
                let reason = String::from_utf8_lossy(&data[5..]).into_owned();
                self.set_open_result(stream_id, Err(reason)).await;
            }
            FRAME_DATA => {
                let sender = self
                    .streams
                    .lock()
                    .await
                    .get(&stream_id)
                    .map(|entry| entry.device_tx.clone());
                if let Some(sender) = sender {
                    // Do not let one blocked local TCP peer stall the
                    // WebSocket reader and every other multiplexed stream.
                    // The per-stream queue is bounded; close only the stream
                    // that exceeds it.
                    if sender.try_send(data.slice(5..)).is_err() {
                        self.streams.lock().await.remove(&stream_id);
                        let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
                    }
                }
            }
            FRAME_CLOSE => {
                self.streams.lock().await.remove(&stream_id);
            }
            _ => {}
        }
    }
}

fn connection_snapshot() -> Result<Vec<Arc<DumbConnection>>> {
    let connections = ACTIVE_CONNECTIONS
        .read()
        .map_err(|_| anyhow::anyhow!("ACTIVE_CONNECTIONS lock poisoned"))?;
    Ok(connections.values().cloned().collect())
}

fn get_connection(user: &str) -> Result<Arc<DumbConnection>> {
    ACTIVE_CONNECTIONS
        .read()
        .map_err(|_| anyhow::anyhow!("ACTIVE_CONNECTIONS lock poisoned"))?
        .get(user)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("user '{user}' is not connected"))
}

pub async fn open_tcp(user: &str) -> Result<ResponseData> {
    let connection = get_connection(user)?;
    let port = connection.open_tcp().await?;
    Ok(ResponseData::Lines(vec![format!("{user}: {port}")]))
}

pub async fn close_tcp(user: &str) -> Result<ResponseData> {
    let connection = get_connection(user)?;
    match connection.close_tcp().await? {
        Some(port) => Ok(ResponseData::Lines(vec![format!("closed {user}: {port}")])),
        None => Ok(ResponseData::Lines(vec![format!("{user}: no TCP forward is open")])),
    }
}

pub async fn list_tcp() -> Result<ResponseData> {
    let mut lines = Vec::new();
    for connection in connection_snapshot()? {
        if let Some(port) = connection.tcp_port().await {
            lines.push(format!("{}: {port}", connection.name()));
        }
    }
    lines.sort();
    if lines.is_empty() {
        lines.push("No TCP forwards are open.".into());
    }
    Ok(ResponseData::Lines(lines))
}

pub fn list_connections() -> Result<ResponseData> {
    let mut lines = connection_snapshot()?
        .into_iter()
        .map(|connection| {
            format!(
                "{} (connected {}s)",
                connection.name(),
                connection.connected_for_secs()
            )
        })
        .collect::<Vec<_>>();
    lines.sort();
    if lines.is_empty() {
        lines.push("No devices are connected.".into());
    }
    Ok(ResponseData::Lines(lines))
}

async fn handler(socket: WebSocket, username: String) {
    let (outbound_tx, mut outbound_rx) = mpsc::channel::<Message>(256);
    let connection = Arc::new(DumbConnection::new(username.clone(), outbound_tx));

    let previous = match ACTIVE_CONNECTIONS.write() {
        Ok(mut connections) => connections.insert(username.clone(), Arc::clone(&connection)),
        Err(_) => {
            Event::error(
                &"registering WebSocket connection".into(),
                &"connection map lock poisoned".into(),
            )
            .dispatch();
            return;
        }
    };

    if let Some(previous) = previous {
        let _ = previous.outbound.send(Message::Close(None)).await;
        let _ = previous.close_tcp().await;
    }

    let (mut sink, mut stream) = socket.split();
    let mut ping_interval = tokio::time::interval(Duration::from_secs(25));
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        connection.handle_device_frame(data).await;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Pong(_))) | Some(Ok(Message::Text(_))) => {}
                }
            }
            outgoing = outbound_rx.recv() => {
                match outgoing {
                    Some(message) => {
                        let closing = matches!(message, Message::Close(_));
                        if sink.send(message).await.is_err() || closing {
                            break;
                        }
                    }
                    None => break,
                }
            }
            _ = ping_interval.tick() => {
                if sink.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
        }
    }

    let _ = connection.close_tcp().await;
    connection.streams.lock().await.clear();

    if let Ok(mut connections) = ACTIVE_CONNECTIONS.write() {
        let is_current = connections
            .get(&username)
            .is_some_and(|current| Arc::ptr_eq(current, &connection));
        if is_current {
            connections.remove(&username);
        }
    }
}

pub async fn main(
    directory: &String,
    user: &String,
    code: &String,
    requestid: &String,
    requestsig: &String,
    time: u64,
    ws: WebSocketUpgrade,
) -> Response {
    let user = match users::DumbUser::get(directory, user) {
        Ok(u) => match u {
            Ok(u) => u,
            Err(e) => {
                Event::reject(user, &"websocket connection".into(), &format!("{e}")).dispatch();
                return StatusCode::FORBIDDEN.into_response();
            }
        },
        Err(e) => {
            Event::error(&format!("getting user {user}"), &format!("{e}")).dispatch();
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    match server::dumb_verify_request(&user, code, requestid, requestsig, time) {
        Ok(v) => match v {
            Ok(_) => {}
            Err(e) => {
                let e = format!("{e}");
                Event::reject(user.name(), &"websocket connection".into(), &e).dispatch();
                return StatusCode::FORBIDDEN.into_response();
            }
        },
        Err(e) => {
            Event::error(&"verifying request".into(), &e).dispatch();
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    let username = user.name().clone();
    Event::info(&format!("WebSocket connected: {username}")).dispatch();
    ws.on_upgrade(move |socket| handler(socket, username))
}
