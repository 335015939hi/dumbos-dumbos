use crate::server;
use anyhow::Result;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::WebSocket;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use dumbtool::events::Event;
use dumbtool::users;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::RwLock;
use std::sync::RwLockReadGuard;
use std::sync::RwLockWriteGuard;

static ACTIVE_CONNECTIONS: LazyLock<RwLock<HashMap<String, DumbConnection>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub fn get_active_connections() -> Result<RwLockReadGuard<'static, HashMap<String, DumbConnection>>>
{
    let guard = ACTIVE_CONNECTIONS
        .read()
        .map_err(|_| anyhow::anyhow!("ACTIVE_CONNECTIONS lock poisoned"))?; // or .unwrap()
    Ok(guard)
}
pub fn get_active_connections_mut()
-> Result<RwLockWriteGuard<'static, HashMap<String, DumbConnection>>> {
    let guard = ACTIVE_CONNECTIONS
        .write()
        .map_err(|_| anyhow::anyhow!("ACTIVE_CONNECTIONS write lock poisoned"))?;
    Ok(guard)
}

pub struct DumbConnection {
    name: String,
    last_checked: u64,
    tcp_port: u16, //the tcp port its listening on; 0 for not listening
}

impl DumbConnection {
    // fowards the connection to a tcp port, returning the opened port
    // pass 0 to port to automatically choose port
    pub fn open_tcp(&mut self, port: u16) -> Result<u16> {
        self.tcp_port = port;
        Ok(0)
    }

    pub fn close_tcp(&mut self) -> Result<()> {
        self.tcp_port = 0;
        Ok(())
    }

    //call this when the connection is dropped
    pub fn dropped(&self) -> Result<()> {
        let mut map = get_active_connections_mut()?;
        map.remove(&self.name);
        Ok(())
    }
}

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
