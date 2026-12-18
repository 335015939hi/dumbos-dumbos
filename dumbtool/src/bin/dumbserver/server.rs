use crate::dumbcode;
use crate::dumbupload;
use crate::dumbwebsocket;
use axum::body::Bytes;
use axum::extract::WebSocketUpgrade;
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Router, extract::Query, routing::any, routing::get, routing::post};
use dumbtool::consts;
use dumbtool::dumb;
use dumbtool::events;
use dumbtool::tables;
use dumbtool::users::DumbUser;
use serde::Deserialize;
use std::sync::Mutex;
use std::sync::OnceLock;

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
        &DIRECTORY.get().unwrap(),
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
        &DIRECTORY.get().unwrap(),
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
        &DIRECTORY.get().unwrap(),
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
    if dumb::verify_chars_secretcode(code) == false {
        return Ok(Err("bad characters found in secret code".into()));
    }
    if dumb::verify_chars_requestid(requestid) == false {
        return Ok(Err("bad characters found in requestid".into()));
    }

    let user_requestid = user.name().clone() + "/" + requestid;

    let user_pubkey = user.pubkey();

    let request_id_table = REQUEST_ID_TABLE.get().unwrap();
    match request_id_table.exists(user_requestid.as_str()) {
        Ok(v) => {
            if v {
                return Ok(Err(format!(
                    "user {} tried to make a duplicate request (id={requestid})",
                    user.name()
                )));
            }
        }
        Err(e) => {
            return Err(format!("error reading REQUEST_ID_TABLE: {e}"));
        }
    }

    match dumb::verify_dumbos_request(
        &user.name(),
        &requestid,
        time,
        &requestsig,
        &String::from_utf8_lossy(user_pubkey).into(),
    ) {
        Ok(_) => {}
        Err(msg) => {
            return Ok(Err(format!("verify_dumbos_request() failed:{msg}")));
        }
    }

    match request_id_table.insert(user_requestid.as_str()) {
        Ok(_) => return Ok(Ok(())),
        Err(e) => {
            return Err(format!("consuming request id failed:{e}"));
        }
    }
}

async fn default_route() -> StatusCode {
    return StatusCode::NOT_FOUND;
}

pub async fn main(
    _allow_output: bool,
    directory: String,
    port: u32,
    shutdown_rx: Option<tokio::sync::oneshot::Receiver<()>>,
) {
    DIRECTORY.set(directory).unwrap();
    match REQUEST_ID_TABLE.set(
        match tables::RequestIdTable::open(crate::FJALL_DB.get().unwrap()) {
            Ok(v) => v,
            Err(e) => {
                panic!("failed to open requestId table:{e}");
            }
        },
    ) {
        Ok(_) => {}
        Err(_) => {
            panic!("failed to open requestId table: OnceLock");
        }
    }
    match events::EVENTS_TABLE.set(Mutex::new(
        match tables::EventsTable::open(crate::FJALL_DB.get().unwrap()) {
            Ok(v) => v,
            Err(e) => {
                panic!("failed to open EVENTS_TABLE:{e}");
            }
        },
    )) {
        Ok(_) => {}
        Err(_) => {
            panic!("failed to open EVENTS_TABLE: OnceLock");
        }
    };

    let server: Router = Router::new()
        .route(consts::DUMB_URL_CODE_PATH, get(dumbcode))
        .route(consts::DUMB_URL_UPLOAD_PATH, post(dumbpost))
        .route(consts::DUMB_URL_WEBSOCKET_PATH, any(dumbsocket))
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
                // Headless mode: wait for Ctrl+C.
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
