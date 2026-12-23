use crate::consts;
use crate::dumb;
use crate::dumbutil;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use core::fmt;
use std::ffi::OsString;
use std::fmt::Write;
use std::fs;
use std::io::Write as IoWrite;
use std::os::unix::fs::OpenOptionsExt;

pub struct DumbUser {
    name: String,
    fancyname: String,
    pubkey: Vec<u8>,
    datapath: String,
    blob_file_path: String,
}

impl DumbUser {
    pub fn new(directory: &String, username: &str, fancyname: Option<&str>) -> Result<Self> {
        ensure!(
            dumb::verify_chars_username(&username.into()),
            "invalid characters in username"
        );

        let user_path = dumbutil::create_user_path(directory, &username.into());
        let user_blob_file_path = dumbutil::create_user_blob_path(directory, &username.into());
        let user_pubkey_path = dumbutil::create_user_pubkey_path(directory, &username.into());
        let user_fancyname_path = dumbutil::create_user_fancyname_path(directory, &username.into());

        ensure!(
            fs::exists(&user_path)? == false,
            format!("user {username} already exists")
        );

        let fancyname = match fancyname {
            Some(n) => n,
            None => username,
        };

        let keypair = dumb::ed25519_generate_keys()?;
        let public_key = keypair.0;
        let private_key = keypair.1;
        let mut user_blob = dumb::make_user(&username.into(), &private_key)?;
        dumb::user_set_fancy_name(&mut user_blob, &fancyname.into())?;

        fs::create_dir_all(&user_path)?;
        fs::write(&user_pubkey_path, &public_key.clone().into_bytes())?;
        fs::write(&user_fancyname_path, &fancyname)?;
        let mut user_blob_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&user_blob_file_path)?;
        user_blob_file.write_all(&user_blob)?;
        Ok(Self {
            name: username.into(),
            fancyname: fancyname.into(),
            pubkey: public_key.into(),
            datapath: user_path,
            blob_file_path: user_blob_file_path,
        })
    }

    pub fn get(directory: &String, username: &str) -> Result<Result<Self>> {
        if !dumb::verify_chars_username(&username.into()) {
            return Ok(Err(anyhow::anyhow!("invalid characters in username")));
        }

        let user_path = dumbutil::create_user_path(directory, &username.into());
        let user_pubkey_path = dumbutil::create_user_pubkey_path(directory, &username.into());
        let user_fancyname_path = dumbutil::create_user_fancyname_path(directory, &username.into());
        let user_blob_file_path = dumbutil::create_user_blob_path(directory, &username.into());

        let fancyname = match fs::read(user_fancyname_path) {
            Ok(v) => String::from_utf8(v)?,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::NotFound {
                    String::from(username)
                } else {
                    bail!(e);
                }
            }
        };

        let pubkey = fs::read(user_pubkey_path);
        let pubkey = match pubkey {
            Ok(v) => v,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::NotFound {
                    return Ok(Err(anyhow::anyhow!(format!(
                        "user {username} does not exist"
                    ))));
                } else {
                    bail!(e);
                }
            }
        };

        Ok(Ok(Self {
            name: username.into(),
            fancyname: fancyname,
            pubkey: pubkey,
            datapath: user_path,
            blob_file_path: user_blob_file_path,
        }))
    }
    pub fn get_all(directory: &String) -> Result<Vec<Self>> {
        let mut user_list: Vec<DumbUser> = vec![];
        for maybeuser in fs::read_dir(format!("{directory}/{}", consts::USERDATA_PREFIX))? {
            let maybeuser = maybeuser?;
            let keyfile = maybeuser.path().join(consts::SERVER_USER_PUBKEY_FILE);
            if keyfile.is_file() {
                let username = maybeuser.file_name();
                let username = username.to_string_lossy().into_owned();
                if dumb::verify_chars_username(&username) {
                    user_list.push(DumbUser::get(directory, username.as_str())??);
                }
            }
        }
        Ok(user_list)
    }

    pub fn name(&self) -> &String {
        &self.name
    }
    pub fn fancyname(&self) -> &String {
        &self.fancyname
    }
    pub fn pubkey(&self) -> &Vec<u8> {
        &self.pubkey
    }
    pub fn path(&self) -> &String {
        &self.datapath
    }

    pub fn get_blob(&self) -> Result<String> {
        let data = std::fs::read(&self.blob_file_path)?;
        let mut s = String::with_capacity(data.len() * 2);
        for b in data {
            // Use {:02X} for uppercase hex
            write!(&mut s, "{:02x}", b)?;
        }
        Ok(s)
    }

    pub fn uploaded_data_files(&self) -> Result<Vec<OsString>> {
        let mut result: Vec<OsString> = vec![];
        for file in std::fs::read_dir(self.path())? {
            let file = file?;
            let basename = file.file_name().to_string_lossy().into_owned();
            let file = file.path().into_os_string();
            if basename.starts_with(consts::UPLOAD_FILE_PREFIX) {
                result.push(file);
            }
        }
        Ok(result)
    }
}

impl fmt::Display for DumbUser {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.name == self.fancyname {
            write!(f, "{}", self.name)
        } else {
            write!(f, "{} ({})", self.fancyname, self.name)
        }
    }
}
