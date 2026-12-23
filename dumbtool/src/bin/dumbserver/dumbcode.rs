use axum::http::StatusCode;
use dumbtool::dumb;
use dumbtool::dumb::DumbPayload;
use dumbtool::events::Event;
use dumbtool::users;

use crate::server;

unsafe extern "C" {
    // defined in c/server_private_key.c
    fn server_internal_get_private_key() -> *const std::os::raw::c_char;
}

fn get_private_key() -> String {
    let k: String;
    unsafe {
        let key = server_internal_get_private_key();
        k = std::ffi::CStr::from_ptr(key).to_string_lossy().into_owned();
    }
    k
}

pub async fn main(
    directory: &String,
    user: &String,
    code: &String,
    requestid: &String,
    requestsig: &String,
    time: u64,
) -> Result<Vec<u8>, StatusCode> {
    let user = match users::DumbUser::get(directory, user) {
        Ok(u) => match u {
            Ok(u) => u,
            Err(e) => {
                Event::reject_code(user, code, false, &format!("{e}")).dispatch();
                return Err(StatusCode::FORBIDDEN);
            }
        },
        Err(e) => {
            Event::error(&format!("getting user {user}"), &format!("{e}")).dispatch();
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    match server::dumb_verify_request(&user, &code, &requestid, &requestsig, time) {
        Ok(v) => match v {
            Ok(_) => {}
            Err(e) => {
                Event::reject(user.name(), &format!("using code {code}"), &e).dispatch();
                return Err(StatusCode::FORBIDDEN);
            }
        },
        Err(e) => {
            Event::error(&String::from("verifying request"), &e).dispatch();
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }

    let dumbpayload = DumbPayload::get(directory, &code, Some(&user), true);
    let mut dumbpayload = match dumbpayload {
        Ok(v) => match v {
            Some(v) => v,
            None => return Err(StatusCode::FORBIDDEN),
        },
        Err(_) => {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let is_code_personal = dumbpayload.is_personal;

    if dumb::check_expire_and_set(&mut dumbpayload) {
        //code is expired
        println!("code {code} requestedby user {user} is expired");
        Event::reject_code(user.name(), code, is_code_personal, &"expired".into()).dispatch();
        return Err(StatusCode::FORBIDDEN);
    }

    if dumbpayload.source_path != "" {
        if let Err(e) = dumbpayload.write_to_file(&dumbpayload.source_path) {
            Event::error(&"persisting payload expiry".into(), &format!("{e}")).dispatch();
        }
    }

    match dumb::sign(&mut dumbpayload, &get_private_key()) {
        Ok(_) => {}
        Err(e) => {
            let e = format!("{e}");
            Event::error(&"signing payload".into(), &e).dispatch();
            println!("failed to sign payload:{e}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }

    let dumbpayload = match dumbpayload.to_u8() {
        Ok(v) => v,
        Err(e) => {
            let e = format!("{e}");
            Event::error(&"dumbpayload_to_u8()".into(), &e).dispatch();
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    Event::code(user.name(), code, is_code_personal).dispatch();

    return Ok(dumbpayload);
}
