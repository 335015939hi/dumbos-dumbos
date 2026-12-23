use crate::consts;
use crate::dumb;
use crate::dumb::DumbPayload;
use crate::dumbutil;
use crate::events::Event;
use crate::users::DumbUser;
use crate::util;
use anyhow::Result;
use std::ffi::CString;
use std::fs;
use std::path::Path;

impl DumbPayload {
    pub fn new() -> Result<Self> {
        dumb::create_new()
    }
    pub fn from_file(path: &String) -> Result<Self> {
        dumb::read_from_file(path)
    }
    pub fn from_file_header_only(path: &String) -> Result<Self> {
        dumb::read_from_file_header_only(path)
    }
    pub fn from_u8(data: &Vec<u8>) -> Result<Self> {
        dumb::u8_to_dumbpayload(data)
    }
    pub fn clone(&self) -> Result<Self> {
        dumb::payload_clone(self)
    }

    pub fn get_private(
        directory: &String,
        code: &String,
        user: &DumbUser,
        log_rejects: bool,
    ) -> Result<Option<Self>> {
        DumbPayload::_get_private(directory, code, user, log_rejects, false)
    }
    pub fn get_private_header_only(
        directory: &String,
        code: &String,
        user: &DumbUser,
        log_rejects: bool,
    ) -> Result<Option<Self>> {
        DumbPayload::_get_private(directory, code, user, log_rejects, true)
    }
    fn _get_private(
        directory: &String,
        code: &String,
        user: &DumbUser,
        log_rejects: bool,
        header_only: bool,
    ) -> Result<Option<Self>> {
        let path = match dumbutil::create_code_filename(directory, user.name(), code) {
            Ok(path) => path,
            Err(msg) => {
                if log_rejects {
                    let msg = format!("{msg}");
                    Event::reject_code(user.name(), code, true, &msg).dispatch();
                }
                return Ok(None);
            }
        };
        match Path::new(&path).try_exists() {
            Ok(v) => match v {
                true => {
                    let payload = if header_only {
                        DumbPayload::from_file_header_only(&path)
                    } else {
                        DumbPayload::from_file(&path)
                    };
                    match payload {
                        Ok(mut v) => {
                            v.is_personal = true;
                            return Ok(Some(v));
                        }
                        Err(e) => {
                            Event::error(&format!("getting '{path}' for {user}"), &format!("{e}"))
                                .dispatch();
                            return Err(e);
                        }
                    }
                }
                false => {
                    if log_rejects {
                        Event::reject_code(user.name(), code, false, &"no code found".into())
                            .dispatch();
                    }
                    return Ok(None);
                }
            },
            Err(e) => {
                Event::error(&format!("getting '{path}' for {user}"), &format!("{e}")).dispatch();
                return Err(e.into());
            }
        };
    }
    pub fn get_global(
        directory: &String,
        code: &String,
        user: Option<&DumbUser>,
        log_rejects: bool,
    ) -> Result<Option<Self>> {
        DumbPayload::_get_global(directory, code, user, log_rejects, false)
    }
    pub fn get_global_header_only(
        directory: &String,
        code: &String,
        user: Option<&DumbUser>,
        log_rejects: bool,
    ) -> Result<Option<Self>> {
        DumbPayload::_get_global(directory, code, user, log_rejects, true)
    }
    fn _get_global(
        directory: &String,
        code: &String,
        user: Option<&DumbUser>,
        log_rejects: bool,
        header_only: bool,
    ) -> Result<Option<Self>> {
        let user = match user {
            Some(u) => u.name(),
            None => &"<System>".into(),
        };
        let path = match dumbutil::create_code_filename(directory, &"".into(), code) {
            Ok(path) => path,
            Err(msg) => {
                if log_rejects {
                    let msg = format!("{msg}");
                    Event::reject_code(user, code, false, &msg).dispatch();
                }
                return Ok(None);
            }
        };
        match Path::new(&path).try_exists() {
            Ok(v) => match v {
                true => {
                    let payload = if header_only {
                        DumbPayload::from_file(&path)
                    } else {
                        DumbPayload::from_file_header_only(&path)
                    };

                    match payload {
                        Ok(v) => {
                            return Ok(Some(v));
                        }
                        Err(e) => {
                            Event::error(&format!("getting '{path}' for {user}"), &format!("{e}"))
                                .dispatch();
                            return Err(e);
                        }
                    }
                }
                false => {
                    if log_rejects {
                        Event::reject_code(user, code, false, &"no code found".into()).dispatch();
                    }
                    return Ok(None);
                }
            },
            Err(e) => {
                Event::error(&format!("getting '{path}' for {user}"), &format!("{e}")).dispatch();
                return Err(e.into());
            }
        };
    }
    pub fn get(
        directory: &String,
        code: &String,
        user: Option<&DumbUser>,
        log_rejects: bool,
    ) -> Result<Option<Self>> {
        match user {
            Some(user) => {
                let payload = DumbPayload::get_private(directory, code, user, false)?;
                match payload {
                    Some(v) => {
                        return Ok(Some(v));
                    }
                    None => {}
                }
            }
            None => {}
        }
        DumbPayload::get_global(directory, code, user, log_rejects)
    }
    pub fn list_global(directory: &String) -> Result<Vec<String>> {
        let mut list: Vec<String> = vec![];
        for file in fs::read_dir(directory)? {
            let file = file?;
            let basename = file.file_name().to_string_lossy().into_owned();
            if basename.starts_with(consts::CODE_FILE_PREFIX) {
                let basename = basename.strip_prefix(consts::CODE_FILE_PREFIX).unwrap();
                list.push(basename.into());
            }
        }
        Ok(list)
    }
    pub fn list_private(user: &DumbUser) -> Result<Vec<String>> {
        let mut list: Vec<String> = vec![];
        for file in fs::read_dir(user.path())? {
            let file = file?;
            let basename = file.file_name().to_string_lossy().into_owned();
            if basename.starts_with(consts::CODE_FILE_PREFIX) {
                let basename = basename.strip_prefix(consts::CODE_FILE_PREFIX).unwrap();
                list.push(basename.into());
            }
        }
        Ok(list)
    }

    pub fn write_to_file(&self, path: &String) -> Result<()> {
        dumb::write_to_file(self, path)
    }
    pub fn size(&self) -> usize {
        dumb::payload_size(self)
    }
    pub fn to_u8(&self) -> Result<Vec<u8>> {
        dumb::dumbpayload_to_u8(self)
    }

    pub fn effective_expire_str(expire: &str) -> (bool, bool, i64) {
        let mut is_relative = false;
        let mut is_default = false;
        let mut expire = String::from(expire);
        if expire.len() != 0 {
            if expire.as_bytes()[0] == b':' {
                expire = expire.chars().skip(1).collect();
                is_relative = true;
            }
        }
        let expire: i64 = match expire.parse() {
            Ok(n) => n,
            Err(_e) => {
                is_relative = true;
                is_default = true;
                consts::DEFAULT_EXPIRE_TIMEOUT
            }
        };
        (is_relative, is_default, expire)
    }
    pub fn expire_raw(&self) -> Result<String> {
        dumb::get_expire_raw(self)
    }
    ///returns (is relative time,is default,timestamp in seconds)
    pub fn effective_expire(&self) -> Result<(bool, bool, i64)> {
        let str = self.expire_raw()?;
        Ok(DumbPayload::effective_expire_str(&str))
    }
    pub fn set_expire_default(&mut self) -> Result<()> {
        self.set_expire_raw(&"_".into()) // any invalid string will do
    }
    pub fn set_expire_relative(&mut self, offset: i64) -> Result<()> {
        self.set_expire_raw(&format!(":{offset}"))
    }
    pub fn set_expire_timestamp(&mut self, time: i64) -> Result<()> {
        self.set_expire_raw(&format!("{time}"))
    }
    pub fn set_expire_raw(&mut self, expire: &String) -> Result<()> {
        dumb::set_expire_raw(self, expire)
    }
    pub fn set_command(&mut self, command: &String) -> Result<()> {
        dumb::set_command(self, command)
    }
    pub fn command(&self) -> Result<String> {
        dumb::get_command(self)
    }
    pub fn data(&self) -> Result<Vec<u8>> {
        dumb::get_data(self)
    }
    pub fn set_data(&mut self, data: &Vec<u8>) -> Result<()> {
        dumb::set_data(self, data)
    }
    pub fn clear_data(&mut self) -> Result<()> {
        self.set_data(&vec![])
    }
    pub fn sign(&mut self, key: &String) -> Result<()> {
        dumb::sign(self, key)
    }
    pub fn verify(&self, key: &String) -> Result<bool> {
        dumb::verify(self, key)
    }

    //unused
    /*fn set_data_stringlist(&mut self, strings: &Vec<String>) -> Result<()> {
        let mut data: Vec<u8> = vec![];
        if strings.len() == 0 {
            data.push(0);
        }
        for string in strings {
            data.append(&mut string.clone().into_bytes());
            data.push(0);
        }
        self.set_data(&data)
    }*/
    fn set_command_no_data(&mut self, command: &str) -> Result<()> {
        self.set_command(&command.into())?;
        self.clear_data()
    }

    pub fn command_install_this_apk(&mut self, apk_path: &String) -> Result<()> {
        let apk_data = util::read_file(&apk_path)?;
        self.command_install_this_apkdata(&apk_data)
    }
    pub fn command_install_this_apkdata(&mut self, apk_data: &Vec<u8>) -> Result<()> {
        self.set_command(&consts::CMD_INSTALLTHIS.into())?;
        self.set_data(&apk_data)?;
        Ok(())
    }
    pub fn command_singbox_add(&mut self, name: &String, data_file: &String) -> Result<()> {
        let config_data = util::read_file(data_file)?;
        self.command_singbox_add_data(name, &config_data)
    }
    pub fn command_singbox_add_data(&mut self, name: &String, config_data: &Vec<u8>) -> Result<()> {
        self.set_command(&consts::CMD_SINGBOX_ADD.into())?;
        let mut data = CString::new(name.clone()).unwrap().into_bytes_with_nul();
        data.extend_from_slice(config_data);
        self.set_data(&data)
    }
    pub fn command_singbox_del(&mut self, name: &String) -> Result<()> {
        self.set_command(&consts::CMD_SINGBOX_REMOVE.into())?;
        self.set_data(&CString::new(name.clone()).unwrap().into_bytes_with_nul())
    }
    pub fn command_ok(&mut self) -> Result<()> {
        self.set_command_no_data(consts::CMD_OK)
    }
    pub fn command_file_export(&mut self) -> Result<()> {
        self.set_command_no_data(consts::CMD_FILE_EXPORT)
    }
    pub fn command_file_import(&mut self) -> Result<()> {
        self.set_command_no_data(consts::CMD_FILE_IMPORT)
    }
}
