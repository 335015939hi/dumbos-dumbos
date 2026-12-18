use anyhow::Result;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::WebSocket;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use dumbtool::events::Event;
use dumbtool::users;

use crate::server;

async fn handler(mut socket: WebSocket) {}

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

    match server::dumb_verify_request(&user, &code, &requestid, &requestsig, time) {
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

    ws.on_upgrade(handler)
}
