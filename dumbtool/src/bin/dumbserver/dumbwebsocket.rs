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
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant as TokioInstant;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc, oneshot, watch};

const FRAME_OPEN: u8 = 1;
const FRAME_DATA: u8 = 2;
const FRAME_CLOSE: u8 = 3;
const FRAME_OPEN_OK: u8 = 4;
const FRAME_OPEN_ERR: u8 = 5;
const FRAME_FIN: u8 = 6;

static ACTIVE_CONNECTIONS: LazyLock<RwLock<HashMap<String, Arc<DumbConnection>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

enum StreamMessage {
    Data(Bytes),
    Fin,
}

struct StreamEntry {
    device_tx: mpsc::Sender<StreamMessage>,
    open_tx: Option<oneshot::Sender<std::result::Result<(), String>>>,
    device_fin: bool,
}

struct TcpForward {
    generation: u64,
    port: u16,
    shutdown: watch::Sender<bool>,
    stopped: oneshot::Receiver<()>,
}

pub struct DumbConnection {
    name: String,
    connected_at: Instant,
    outbound: mpsc::Sender<Message>,
    streams: Mutex<HashMap<u32, StreamEntry>>,
    next_stream_id: AtomicU32,
    next_forward_id: AtomicU64,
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
            next_forward_id: AtomicU64::new(1),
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

    async fn send_frame_while_active(
        &self,
        kind: u8,
        stream_id: u32,
        payload: &[u8],
        shutdown: &mut watch::Receiver<bool>,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        tokio::select! {
            result = self.send_frame(kind, stream_id, payload) => result,
            changed = shutdown.changed() => {
                let _ = changed;
                Err(anyhow::anyhow!("TCP forward stopped"))
            }
            changed = cancel.changed() => {
                let _ = changed;
                Err(anyhow::anyhow!("TCP stream cancelled"))
            }
        }
    }

    // Bind only when explicitly requested by dumbtool open-tcp.
    pub async fn open_tcp(self: &Arc<Self>) -> Result<u16> {
        let mut forward = self.tcp_forward.lock().await;
        if let Some(existing) = forward.as_ref() {
            return Ok(existing.port);
        }

        // This listener is intentionally reachable on the server's network
        // interfaces so remote clients can use the forwarded port. Restrict
        // access with the host firewall; the random port is not authentication.
        let listener = TcpListener::bind("0.0.0.0:0")
            .await
            .context("binding TCP forward listener")?;
        let port = listener.local_addr()?.port();

        let mut generation = self.next_forward_id.fetch_add(1, Ordering::Relaxed);
        if generation == 0 {
            generation = self.next_forward_id.fetch_add(1, Ordering::Relaxed);
        }

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (stopped_tx, stopped_rx) = oneshot::channel();
        let connection = Arc::clone(self);
        tokio::spawn(async move {
            connection
                .accept_tcp(listener, shutdown_rx, generation)
                .await;
            let _ = stopped_tx.send(());
        });

        *forward = Some(TcpForward {
            generation,
            port,
            shutdown: shutdown_tx,
            stopped: stopped_rx,
        });
        Ok(port)
    }

    pub async fn close_tcp(&self) -> Result<Option<u16>> {
        let existing = self.tcp_forward.lock().await.take();
        let Some(existing) = existing else {
            return Ok(None);
        };

        let port = existing.port;
        let _ = existing.shutdown.send(true);
        existing
            .stopped
            .await
            .context("waiting for TCP forward listener to stop")?;
        Ok(Some(port))
    }

    pub async fn tcp_port(&self) -> Option<u16> {
        self.tcp_forward
            .lock()
            .await
            .as_ref()
            .map(|forward| forward.port)
    }

    async fn accept_tcp(
        self: Arc<Self>,
        listener: TcpListener,
        mut shutdown: watch::Receiver<bool>,
        generation: u64,
    ) {
        let mut streams = tokio::task::JoinSet::new();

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
                            streams.spawn(async move {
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
                joined = streams.join_next(), if !streams.is_empty() => {
                    if let Some(Err(error)) = joined {
                        Event::error(
                            &"forwarded TCP stream task".into(),
                            &error.to_string(),
                        ).dispatch();
                    }
                }
            }
        }

        drop(listener);

        // Only the task that published this listener may clear it. On an
        // unexpected accept failure this also drops its shutdown sender,
        // cancelling every stream task still owned by this listener.
        let mut forward = self.tcp_forward.lock().await;
        if forward
            .as_ref()
            .is_some_and(|active| active.generation == generation)
        {
            let _ = forward.take();
        }
        drop(forward);

        // close_tcp() does not report success until both the listener and all
        // streams accepted by it have stopped.
        while let Some(result) = streams.join_next().await {
            if let Err(error) = result {
                Event::error(&"forwarded TCP stream task".into(), &error.to_string()).dispatch();
            }
        }
    }

    async fn pump_tcp_to_device<R>(
        &self,
        reader: &mut R,
        stream_id: u32,
        mut shutdown: watch::Receiver<bool>,
        mut cancel: watch::Receiver<bool>,
        cancel_tx: watch::Sender<bool>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin,
    {
        let result: Result<()> = async {
            let mut buffer = vec![0u8; 16 * 1024];
            loop {
                let read_result = tokio::select! {
                    result = reader.read(&mut buffer) => result,
                    changed = shutdown.changed() => {
                        let _ = changed;
                        return Err(anyhow::anyhow!("TCP forward stopped"));
                    }
                    changed = cancel.changed() => {
                        let _ = changed;
                        return Err(anyhow::anyhow!("TCP stream cancelled"));
                    }
                };
                let length = read_result?;
                if length == 0 {
                    self.send_frame_while_active(
                        FRAME_FIN,
                        stream_id,
                        &[],
                        &mut shutdown,
                        &mut cancel,
                    )
                    .await?;
                    return Ok(());
                }

                self.send_frame_while_active(
                    FRAME_DATA,
                    stream_id,
                    &buffer[..length],
                    &mut shutdown,
                    &mut cancel,
                )
                .await?;
            }
        }
        .await;

        if result.is_err() {
            let _ = cancel_tx.send(true);
        }
        result
    }

    async fn pump_device_to_tcp<W>(
        &self,
        writer: &mut W,
        mut device_rx: mpsc::Receiver<StreamMessage>,
        mut shutdown: watch::Receiver<bool>,
        mut cancel: watch::Receiver<bool>,
        cancel_tx: watch::Sender<bool>,
    ) -> Result<()>
    where
        W: AsyncWrite + Unpin,
    {
        let result: Result<()> = async {
            loop {
                let message = tokio::select! {
                    message = device_rx.recv() => message,
                    changed = shutdown.changed() => {
                        let _ = changed;
                        return Err(anyhow::anyhow!("TCP forward stopped"));
                    }
                    changed = cancel.changed() => {
                        let _ = changed;
                        return Err(anyhow::anyhow!("TCP stream cancelled"));
                    }
                };

                match message {
                    Some(StreamMessage::Data(data)) => {
                        let write_result = tokio::select! {
                            result = writer.write_all(&data) => result,
                            changed = shutdown.changed() => {
                                let _ = changed;
                                return Err(anyhow::anyhow!("TCP forward stopped"));
                            }
                            changed = cancel.changed() => {
                                let _ = changed;
                                return Err(anyhow::anyhow!("TCP stream cancelled"));
                            }
                        };
                        write_result?;
                    }
                    Some(StreamMessage::Fin) => {
                        let shutdown_result = tokio::select! {
                            result = writer.shutdown() => result,
                            changed = shutdown.changed() => {
                                let _ = changed;
                                return Err(anyhow::anyhow!("TCP forward stopped"));
                            }
                            changed = cancel.changed() => {
                                let _ = changed;
                                return Err(anyhow::anyhow!("TCP stream cancelled"));
                            }
                        };
                        shutdown_result?;
                        return Ok(());
                    }
                    None => return Err(anyhow::anyhow!("device TCP stream closed")),
                }
            }
        }
        .await;

        if result.is_err() {
            let _ = cancel_tx.send(true);
        }
        result
    }

    async fn forward_tcp(self: Arc<Self>, stream: TcpStream, mut shutdown: watch::Receiver<bool>) {
        let mut stream_id = self.next_stream_id.fetch_add(1, Ordering::Relaxed);
        if stream_id == 0 {
            stream_id = self.next_stream_id.fetch_add(1, Ordering::Relaxed);
        }

        let mut streams = self.streams.lock().await;
        if streams.len() >= 128 {
            return;
        }
        let (device_tx, device_rx) = mpsc::channel::<StreamMessage>(32);
        let (open_tx, open_rx) = oneshot::channel();
        streams.insert(
            stream_id,
            StreamEntry {
                device_tx,
                open_tx: Some(open_tx),
                device_fin: false,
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
        let (cancel_tx, cancel_rx) = watch::channel(false);

        let read_pump = self.pump_tcp_to_device(
            &mut tcp_read,
            stream_id,
            shutdown.clone(),
            cancel_rx.clone(),
            cancel_tx.clone(),
        );
        let write_pump = self.pump_device_to_tcp(
            &mut tcp_write,
            device_rx,
            shutdown.clone(),
            cancel_rx,
            cancel_tx.clone(),
        );

        let (read_result, write_result) = tokio::join!(read_pump, write_pump);
        let _ = cancel_tx.send(true);

        if let Err(_error) = read_result {
            //don't inundate event logs with errors
            //Event::error(&"forwarding TCP data to device".into(), &error.to_string()).dispatch();
        }
        if let Err(_error) = write_result {
            //don't inundate event logs with errors
            //Event::error(&"forwarding device data to TCP".into(), &error.to_string()).dispatch();
        }

        let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
        self.streams.lock().await.remove(&stream_id);
    }

    async fn set_open_result(&self, stream_id: u32, result: std::result::Result<(), String>) {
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

    async fn close_device_stream(&self, stream_id: u32) {
        self.streams.lock().await.remove(&stream_id);
        let _ = self.send_frame(FRAME_CLOSE, stream_id, &[]).await;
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
                let (sender, after_fin) = {
                    let streams = self.streams.lock().await;
                    match streams.get(&stream_id) {
                        Some(entry) if entry.device_fin => (None, true),
                        Some(entry) => (Some(entry.device_tx.clone()), false),
                        None => (None, false),
                    }
                };

                if after_fin {
                    self.close_device_stream(stream_id).await;
                } else if let Some(sender) = sender {
                    // Keep the WebSocket reader nonblocking for other streams.
                    // A full per-stream queue closes only the affected stream.
                    if sender
                        .try_send(StreamMessage::Data(data.slice(5..)))
                        .is_err()
                    {
                        self.close_device_stream(stream_id).await;
                    }
                }
            }
            FRAME_FIN => {
                if !data[5..].is_empty() {
                    self.close_device_stream(stream_id).await;
                    return;
                }

                let sender = {
                    let mut streams = self.streams.lock().await;
                    streams.get_mut(&stream_id).and_then(|entry| {
                        if entry.device_fin {
                            None
                        } else {
                            entry.device_fin = true;
                            Some(entry.device_tx.clone())
                        }
                    })
                };

                if let Some(sender) = sender {
                    if sender.try_send(StreamMessage::Fin).is_err() {
                        self.close_device_stream(stream_id).await;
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

pub fn get_connection(user: &str) -> Result<Arc<DumbConnection>> {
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
        None => Ok(ResponseData::Lines(vec![format!(
            "{user}: no TCP forward is open"
        )])),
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

    // Require a matching Pong within 60 seconds. Ping payloads carry a
    // monotonically increasing token so unrelated/stale Pong frames do not
    // keep a dead connection alive.
    let mut ping_sequence = 0u64;
    let mut awaiting_pongs = HashSet::<[u8; 8]>::new();
    let pong_deadline = tokio::time::sleep_until(
        TokioInstant::now() + Duration::from_secs(60),
    );
    tokio::pin!(pong_deadline);

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        tokio::select! {
                            _ = connection.handle_device_frame(data) => {}
                            _ = &mut pong_deadline => {
                                Event::error(
                                    &"WebSocket heartbeat".into(),
                                    &"client failed to respond to Ping within 60 seconds".into(),
                                ).dispatch();
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let send_result = tokio::select! {
                            result = sink.send(Message::Pong(payload)) => result,
                            _ = &mut pong_deadline => {
                                Event::error(
                                    &"WebSocket heartbeat".into(),
                                    &"client failed to respond to Ping within 60 seconds".into(),
                                ).dispatch();
                                break;
                            }
                        };
                        if send_result.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(payload))) => {
                        if let Ok(token) = <[u8; 8]>::try_from(payload.as_ref()) {
                            if awaiting_pongs.remove(&token) {
                                // A matching Pong proves the peer received a
                                // recent Ping. Older outstanding tokens can
                                // now be discarded.
                                awaiting_pongs.clear();
                                pong_deadline.as_mut().reset(
                                    TokioInstant::now() + Duration::from_secs(60),
                                );
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Text(_))) => {}
                }
            }
            outgoing = outbound_rx.recv() => {
                match outgoing {
                    Some(message) => {
                        let closing = matches!(message, Message::Close(_));
                        let send_result = tokio::select! {
                            result = sink.send(message) => result,
                            _ = &mut pong_deadline => {
                                Event::error(
                                    &"WebSocket heartbeat".into(),
                                    &"client failed to respond to Ping within 60 seconds".into(),
                                ).dispatch();
                                break;
                            }
                        };
                        if send_result.is_err() || closing {
                            break;
                        }
                    }
                    None => break,
                }
            }
            _ = ping_interval.tick() => {
                ping_sequence = ping_sequence.wrapping_add(1);
                let token = ping_sequence.to_be_bytes();
                awaiting_pongs.insert(token);
                let ping_result = tokio::select! {
                    result = sink.send(Message::Ping(Bytes::copy_from_slice(&token))) => result,
                    _ = &mut pong_deadline => {
                        Event::error(
                            &"WebSocket heartbeat".into(),
                            &"client failed to respond to Ping within 60 seconds".into(),
                        ).dispatch();
                        break;
                    }
                };
                if ping_result.is_err() {
                    break;
                }
            }
            _ = &mut pong_deadline => {
                Event::error(
                    &"WebSocket heartbeat".into(),
                    &"client failed to respond to Ping within 60 seconds".into(),
                ).dispatch();
                break;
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
    //Event::info(&format!("WebSocket connected: {username}")).dispatch();
    ws.on_upgrade(move |socket| handler(socket, username))
}
