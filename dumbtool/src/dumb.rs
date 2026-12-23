use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use std::ffi::CStr;
use std::ffi::CString;
use std::io;
use std::os::raw::c_char;
use std::os::raw::c_int;
use std::os::raw::c_void;
use std::ptr;

#[repr(C)]
#[allow(non_camel_case_types)]
struct DUMB_PAYLOAD {
    _private: [u8; 0],
}

pub struct DumbPayload {
    ptr: *mut DUMB_PAYLOAD,
    size: usize,
    pub is_personal: bool,
    pub source_path: String,
}

impl Drop for DumbPayload {
    fn drop(&mut self) {
        if self.ptr == std::ptr::null_mut() {
            return;
        }
        unsafe {
            let ptr: *mut c_void = self.ptr.cast();
            libc::free(ptr);
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub fn u8_to_dumbpayload_nocheck(data: &Vec<u8>) -> Result<DumbPayload> {
    unsafe {
        let ptr = libc::malloc(data.len()) as *mut u8;

        if ptr.is_null() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("malloc failed");
        }

        ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());

        Ok(DumbPayload {
            ptr: ptr as *mut DUMB_PAYLOAD,
            size: data.len(),
            is_personal: false,
            source_path: "".into(),
        })
    }
}

pub fn u8_to_dumbpayload(data: &Vec<u8>) -> Result<DumbPayload> {
    unsafe {
        ensure!(data.len() >= dp_get_base_size(), "invalid payload");
    }
    let payload = u8_to_dumbpayload_nocheck(data)?;
    unsafe {
        if dp_validate_size(payload.ptr, data.len()) == false {
            bail!("invalid payload");
        }
    }
    Ok(payload)
}

pub fn dumbpayload_to_u8(payload: &DumbPayload) -> Result<Vec<u8>> {
    let size: usize;
    let result: Vec<u8>;
    unsafe {
        ensure!(
            dp_validate_size(payload.ptr, payload.size),
            "invalid payload"
        );
        size = dp_get_base_size() + dp_get_data_size(payload.ptr) as usize;
        result = std::slice::from_raw_parts(payload.ptr as *const u8, size).to_vec();
    }
    Ok(result)
}

unsafe extern "C" {
    //defined in dumb.h
    fn dp_create_new() -> *mut DUMB_PAYLOAD;
    fn dp_write_to_file(payload: *const DUMB_PAYLOAD, pathname: *const c_char) -> c_int;
    fn dp_get_command(payload: *const DUMB_PAYLOAD) -> *const c_char;
    fn dp_set_command(payload: *mut DUMB_PAYLOAD, command: *const c_char) -> c_int;
    fn dp_malloc_load(path: *const c_char, ret_size: *mut usize) -> *mut DUMB_PAYLOAD;
    fn dp_malloc_load_header_only(path: *const c_char, ret_size: *mut usize) -> *mut DUMB_PAYLOAD;
    fn dp_validate_size(payload: *const DUMB_PAYLOAD, detected_full_size: usize) -> bool;
    fn dp_set_data(
        payload: *mut DUMB_PAYLOAD,
        data: *const c_void,
        size: usize,
    ) -> *mut DUMB_PAYLOAD;
    fn dp_malloc_get_data(payload: *const DUMB_PAYLOAD, size_dest: *mut usize) -> *mut c_void;
    fn dp_get_expire_str(payload: *const DUMB_PAYLOAD) -> *const c_char;
    fn dp_set_expire_str(payload: *mut DUMB_PAYLOAD, expire_string: *const c_char) -> c_int;
    fn dumb_code_verify_chars(code: *const c_char) -> bool;
    fn dp_get_base_size() -> usize;
    fn dp_get_data_size(payload: *const DUMB_PAYLOAD) -> isize;
    fn dp_is_expired(payload: *mut DUMB_PAYLOAD) -> bool;
    fn dp_sign(paylod: *mut DUMB_PAYLOAD, size: usize, private_key_hex: *const c_char) -> c_int;
    fn dp_verify(payload: *mut DUMB_PAYLOAD, size: usize, pubkey_hex: *const c_char) -> c_int;
    //defined in requestid.h
    fn request_id_verify(
        user: *const c_char,
        request_id: *const c_char,
        request_time_str: *const c_char,
        signature: *const c_char,
        pub_key_hex: *const c_char,
    ) -> c_int;
    fn dumbos_alloc_new_user(user: *const c_char, priv_key_hex: *const c_char) -> *mut c_void;
    fn dumbos_user_data_size() -> usize;
    fn dumbos_set_fancy_name(data: *mut c_void, name: *const c_char) -> c_int;
    fn request_id_verify_chars(request: *const c_char) -> bool;
    fn dumbos_user_verify_chars(user: *const c_char) -> bool;
    //defined in ed25519.h
    fn ed25519_generate_keypair_hex(public_hex: *mut c_char, private_hex: *mut c_char) -> c_int;
    //other stuff
    fn get_secret_code_allowed_chars() -> *const c_char;
}

pub fn secret_code_allowed_chars() -> &'static str {
    unsafe {
        CStr::from_ptr(get_secret_code_allowed_chars())
            .to_str()
            .unwrap()
    }
}

pub fn ed25519_generate_keys() -> Result<(String, String)> {
    //defined in ed25519.h
    let public_key_hex_size = 65;
    //defined in ed25519.h
    let private_key_hex_size = 65;
    let mut public_key: Vec<u8> = vec![0; public_key_hex_size];
    let mut private_key: Vec<u8> = vec![0; private_key_hex_size];
    unsafe {
        let status = ed25519_generate_keypair_hex(
            public_key.as_mut_ptr() as *mut c_char,
            private_key.as_mut_ptr() as *mut c_char,
        );
        if status != 0 {
            let err = errno::errno();
            bail!("ed25519_generate_keypair_hex() failed:{} ({err})", err.0);
        }
        let public_key = CStr::from_ptr(public_key.as_ptr() as *const c_char)
            .to_str()
            .unwrap()
            .to_owned();
        let private_key = CStr::from_ptr(private_key.as_ptr() as *const c_char)
            .to_str()
            .unwrap()
            .to_owned();
        return Ok((public_key, private_key));
    }
}

pub fn set_expire_raw(payload: &mut DumbPayload, expire: &String) -> Result<()> {
    unsafe {
        let result =
            dp_set_expire_str(payload.ptr, CString::new(expire.as_str()).unwrap().as_ptr());
        if result != 0 {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_set_expire_str() failed");
        }
    }
    Ok(())
}
pub fn get_expire_raw(payload: &DumbPayload) -> Result<String> {
    let expire: String;
    unsafe {
        let result = dp_get_expire_str(payload.ptr);
        if result == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_get_expire_str() failed");
        }
        expire = CStr::from_ptr(result).to_str().unwrap().to_owned();
    }
    return Ok(expire);
}

pub fn create_new() -> Result<DumbPayload> {
    let new_payload: *mut DUMB_PAYLOAD;
    let size;
    unsafe {
        size = dp_get_base_size();
        new_payload = dp_create_new();
        if new_payload == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_create_new() failed");
        }
    }
    return Ok(DumbPayload {
        ptr: new_payload,
        size: size,
        is_personal: false,
        source_path: "".into(),
    });
}

pub fn write_to_file(payload: &DumbPayload, path: &String) -> Result<()> {
    let result;
    unsafe {
        result = dp_write_to_file(payload.ptr, CString::new(path.as_str()).unwrap().as_ptr());
    }
    if result != 0 {
        let err = errno::errno();
        let err = io::Error::from_raw_os_error(err.0);
        return Err(err).context("dp_write_to_file() failed");
    }
    Ok(())
}

pub fn read_from_file(path: &String) -> Result<DumbPayload> {
    let mut size: usize = 0;
    let payload: *mut DUMB_PAYLOAD;
    unsafe {
        payload = dp_malloc_load(CString::new(path.as_str()).unwrap().as_ptr(), &mut size);
        if payload == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_malloc_load() failed");
        }
        if !dp_validate_size(payload, size) {
            libc::free(payload.cast());
            bail!("malformed payload detected (stated size doesn't match detected size)");
        }
    }
    return Ok(DumbPayload {
        ptr: payload,
        size: size,
        is_personal: false,
        source_path: path.clone(),
    });
}

pub fn read_from_file_header_only(path: &String) -> Result<DumbPayload> {
    let mut size: usize = 0;
    let payload: *mut DUMB_PAYLOAD;
    unsafe {
        payload =
            dp_malloc_load_header_only(CString::new(path.as_str()).unwrap().as_ptr(), &mut size);
        if payload == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_malloc_load_header_only() failed");
        }
    }
    return Ok(DumbPayload {
        ptr: payload,
        size: size,
        is_personal: false,
        source_path: path.clone(),
    });
}

pub fn get_command(payload: &DumbPayload) -> Result<String> {
    let command: *const c_char;
    unsafe {
        command = dp_get_command(payload.ptr);
        if command == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_get_command() failed");
        }
    }
    let command = unsafe { CStr::from_ptr(command).to_str().unwrap().to_owned() };
    Ok(command)
}

pub fn set_command(payload: &mut DumbPayload, command: &String) -> Result<()> {
    unsafe {
        let result = dp_set_command(
            payload.ptr,
            CString::new(command.as_str()).unwrap().as_ptr(),
        );
        if result != 0 {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_set_command() failed");
        }
    }
    Ok(())
}

pub fn set_data(payload: &mut DumbPayload, data: &Vec<u8>) -> Result<()> {
    let size: usize = data.len();
    unsafe {
        let data: *const c_void = data.as_ptr().cast();
        let new_payload = dp_set_data(payload.ptr, data, size);
        if new_payload == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dp_set_data() failed");
        }
        payload.ptr = new_payload;
        payload.size = dp_get_base_size() + size;
    }
    return Ok(());
}

pub fn get_data(payload: &DumbPayload) -> Result<Vec<u8>> {
    let result: Vec<u8>;
    unsafe {
        let mut size: usize = 0;
        let data = dp_malloc_get_data(payload.ptr, &mut size);
        if data == std::ptr::null_mut() {
            let err = errno::errno();
            if err.0 == 0 {
                return Ok(vec![]);
            } else {
                let err = io::Error::from_raw_os_error(err.0);
                return Err(err).context("dp_get_data() failed");
            }
        }
        result = std::slice::from_raw_parts(data as *const u8, size).to_vec();
        libc::free(data);
    }
    return Ok(result);
}

pub fn make_user(username: &String, priv_key: &String) -> Result<Vec<u8>> {
    let data: Vec<u8>;
    unsafe {
        let size = dumbos_user_data_size();
        let data_raw = dumbos_alloc_new_user(
            CString::new(username.as_str()).unwrap().as_ptr(),
            CString::new(priv_key.as_str()).unwrap().as_ptr(),
        );
        if data_raw == std::ptr::null_mut() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dumbos_alloc_new_user() failed");
        }
        data = std::slice::from_raw_parts(data_raw as *const u8, size).to_vec();
    }
    Ok(data)
}

pub fn user_set_fancy_name(user_data: &mut Vec<u8>, fancy_name: &String) -> Result<()> {
    let fancy_name =
        CString::new(fancy_name.as_str()).expect("String contained internal null byte");
    let fancy_name = fancy_name.as_ptr();
    unsafe {
        if user_data.len() != dumbos_user_data_size() {
            bail!("user_set_fancy_name(): recieved invalid data");
        }
        let status = dumbos_set_fancy_name(user_data.as_mut_ptr() as *mut c_void, fancy_name);
        if status != 0 {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("dumbos_set_fancy_name() failed");
        }
    }
    Ok(())
}

pub fn verify_chars_requestid(requestid: &String) -> bool {
    unsafe {
        request_id_verify_chars(CString::new(requestid.as_str()).unwrap().as_ptr() as *const c_char)
    }
}

pub fn verify_chars_username(username: &String) -> bool {
    unsafe {
        dumbos_user_verify_chars(CString::new(username.as_str()).unwrap().as_ptr() as *const c_char)
    }
}

pub fn verify_chars_secretcode(code: &String) -> bool {
    unsafe {
        dumb_code_verify_chars(CString::new(code.as_str()).unwrap().as_ptr() as *const c_char)
    }
}

pub fn verify_dumbos_request(
    user: &String,
    request_id: &String,
    request_time: u64,
    signature: &String,
    pubkey_hex: &String,
) -> Result<()> {
    let request_time = format!("{request_time}");
    let verify_result;
    unsafe {
        verify_result = request_id_verify(
            CString::new(user.as_str()).unwrap().as_ptr(),
            CString::new(request_id.as_str()).unwrap().as_ptr(),
            CString::new(request_time.as_str()).unwrap().as_ptr(),
            CString::new(signature.as_str()).unwrap().as_ptr(),
            CString::new(pubkey_hex.as_str()).unwrap().as_ptr(),
        );
    }
    if verify_result != 0 {
        let err = errno::errno();
        let err = io::Error::from_raw_os_error(err.0);
        return Err(err).context("verify_dumbos_request() failed");
    }
    Ok(())
}

pub fn check_expire_and_set(payload: &mut DumbPayload) -> bool {
    unsafe {
        return dp_is_expired(payload.ptr);
    }
}

pub fn sign(payload: &mut DumbPayload, priv_key: &String) -> Result<()> {
    let result;
    unsafe {
        let size = dp_get_data_size(payload.ptr) as usize + dp_get_base_size();
        ensure!(
            dp_validate_size(payload.ptr, size) == true,
            "invalid payload"
        );
        result = dp_sign(
            payload.ptr,
            size,
            CString::new(priv_key.as_str()).unwrap().as_ptr(),
        );
    }
    if result != 0 {
        let err = errno::errno();
        let err = io::Error::from_raw_os_error(err.0);
        return Err(err).context("dp_sign() failed");
    }
    Ok(())
}

pub fn verify(payload: &DumbPayload, pub_key: &String) -> Result<bool> {
    let payload = payload.clone()?;
    let size;
    let result;
    unsafe {
        size = dp_get_base_size() + dp_get_data_size(payload.ptr) as usize;
        result = dp_verify(
            payload.ptr,
            size,
            CString::new(pub_key.as_str()).unwrap().as_ptr(),
        );
    }
    if result != 0 {
        let err = errno::errno();
        if err.0 == libc::EPERM {
            //dp_verify() sets errno to EPERM when signature rejected but otherwise valid.
            //see ed25519_verify_hex() in ed25519.c
            return Ok(false);
        }
        let err = io::Error::from_raw_os_error(err.0);
        return Err(err).context("dp_verify() failed");
    }
    Ok(true)
}

pub fn payload_clone(payload: &DumbPayload) -> Result<DumbPayload> {
    let ptr;
    unsafe {
        ptr = libc::malloc(payload.size);
        if ptr.is_null() {
            let err = errno::errno();
            let err = io::Error::from_raw_os_error(err.0);
            return Err(err).context("malloc() failed");
        }
        libc::memcpy(ptr, payload.ptr as *const c_void, payload.size);
    }
    Ok(DumbPayload {
        ptr: ptr as *mut DUMB_PAYLOAD,
        size: payload.size,
        is_personal: false,
        source_path: payload.source_path.clone(),
    })
}

pub fn payload_size(payload: &DumbPayload) -> usize {
    payload.size
}
