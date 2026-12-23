use crate::dumbcode;
use crate::dumbupload;
use crate::dumbwebsocket;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Router, extract::Query, routing::any, routing::get, routing::post};
use dumbtool::consts;
use dumbtool::dumb;
use dumbtool::events;
use dumbtool::log;
use dumbtool::tables;
use dumbtool::users::DumbUser;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::thread;

static DIRECTORY: OnceLock<String> = OnceLock::new();
pub static REQUEST_ID_TABLE: OnceLock<tables::RequestIdTable> = OnceLock::new();

#[derive(Deserialize)]
// see daemon/secret_code.c
struct DumbRequestParams {
    user: String,
    code: String,
    requestid: String,
    requestsig: String,
    time: u64,
}

async fn dumbcode(Query(q): Query<DumbRequestParams>) -> Result<Vec<u8>, StatusCode> {
    dumbcode::main(
        DIRECTORY.get().unwrap(),
        &q.user,
        &q.code,
        &q.requestid,
        &q.requestsig,
        q.time,
    )
    .await
}

async fn dumbpost(Query(q): Query<DumbRequestParams>, data: Bytes) -> Result<String, StatusCode> {
    dumbupload::main(
        DIRECTORY.get().unwrap(),
        &q.user,
        &q.code,
        &q.requestid,
        &q.requestsig,
        q.time,
        data.to_vec(),
    )
    .await
}

async fn dumbsocket(Query(q): Query<DumbRequestParams>, ws: WebSocketUpgrade) -> Response {
    dumbwebsocket::main(
        DIRECTORY.get().unwrap(),
        &q.user,
        &q.code,
        &q.requestid,
        &q.requestsig,
        q.time,
        ws,
    )
    .await
}

pub fn dumb_verify_request(
    user: &DumbUser,
    code: &String,
    requestid: &String,
    requestsig: &String,
    time: u64,
) -> Result<Result<(), String>, String> {
    if !dumb::verify_chars_secretcode(code) {
        return Ok(Err("bad characters found in secret code".into()));
    }
    if !dumb::verify_chars_requestid(requestid) {
        return Ok(Err("bad characters found in requestid".into()));
    }

    let user_requestid = user.name().clone() + "/" + requestid;
    let user_pubkey = user.pubkey();
    let request_id_table = REQUEST_ID_TABLE.get().unwrap();

    match request_id_table.exists(user_requestid.as_str()) {
        Ok(true) => {
            return Ok(Err(format!(
                "user {} tried to make a duplicate request (id={requestid})",
                user.name()
            )));
        }
        Ok(false) => {}
        Err(e) => return Err(format!("error reading REQUEST_ID_TABLE: {e}")),
    }

    if let Err(msg) = dumb::verify_dumbos_request(
        user.name(),
        requestid,
        time,
        requestsig,
        &String::from_utf8_lossy(user_pubkey).into(),
    ) {
        return Ok(Err(format!("verify_dumbos_request() failed:{msg}")));
    }

    request_id_table
        .insert(user_requestid.as_str())
        .map_err(|e| format!("consuming request id failed:{e}"))?;
    Ok(Ok(()))
}

async fn default_route() -> StatusCode {
    StatusCode::NOT_FOUND
}

pub async fn main(headless: bool, directory: String, port: u32, socket: PathBuf) {
    if DIRECTORY.set(directory.clone()).is_err() {
        panic!("server DIRECTORY was initialized more than once");
    }

    let request_ids = tables::RequestIdTable::open(crate::FJALL_DB.get().unwrap())
        .expect("failed to open requestId table");
    if REQUEST_ID_TABLE.set(request_ids).is_err() {
        panic!("REQUEST_ID_TABLE was initialized more than once");
    }

    let events_table = tables::EventsTable::open(crate::FJALL_DB.get().unwrap())
        .expect("failed to open EVENTS_TABLE");
    if events::EVENTS_TABLE.set(Mutex::new(events_table)).is_err() {
        panic!("EVENTS_TABLE was initialized more than once");
    }

    // Bind before launching the UI or HTTP listener so startup failures are
    // reported immediately rather than leaving a half-running server.
    let ipc_listener = crate::ipc::bind(&socket)
        .await
        .unwrap_or_else(|e| panic!("failed to bind IPC socket {}: {e:#}", socket.display()));

    tokio::spawn(async move {
        if let Err(e) = crate::ipc::serve(ipc_listener, directory).await {
            eprintln!("IPC server stopped: {e:#}");
        }
    });

    // Shared database state is initialized before starting the UI.
    let shutdown_rx = if !headless {
        log::set_verbosity("none").unwrap();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        thread::spawn(move || {
            crate::ui::main::main();
            let _ = shutdown_tx.send(());
        });
        Some(shutdown_rx)
    } else {
        None
    };

    let server: Router = Router::new()
        .route(consts::DUMB_URL_CODE_PATH, get(dumbcode))
        .route(consts::DUMB_URL_UPLOAD_PATH, post(dumbpost))
        .route(consts::DUMB_URL_WEBSOCKET_PATH, any(dumbsocket))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024))
        .fallback(get(default_route));
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .unwrap();

    let shutdown = async move {
        match shutdown_rx {
            Some(rx) => {
                tokio::select! {
                    _ = rx => {},
                    _ = tokio::signal::ctrl_c() => {},
                }
            }
            None => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    };

    events::Event::info(&"Starting server".into()).dispatch();
    axum::serve(listener, server)
        .with_graceful_shutdown(shutdown)
        .await
        .unwrap();
    events::Event::info(&"Shutting down server".into()).dispatch();
}
