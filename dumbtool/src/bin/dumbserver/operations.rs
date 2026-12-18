use anyhow::{Context, Result, anyhow, bail, ensure};
use dumbtool::dumb::DumbPayload;
use dumbtool::dumbutil;
use dumbtool::events;
use dumbtool::ipc::{CodeTarget, Command, PayloadCommand, ResponseData};
use dumbtool::users::DumbUser;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

static OPERATION_LOCK: Mutex<()> = Mutex::new(());

fn payload_path(directory: &String, target: &CodeTarget) -> Result<String> {
    let user = target.user.as_deref().unwrap_or("");
    if !user.is_empty() {
        DumbUser::get(directory, user)?
            .map_err(|e| anyhow!("user '{user}' does not exist: {e}"))?;
    }
    dumbutil::create_code_filename(directory, &user.to_owned(), &target.code)
}

fn for_each_payload(
    directory: &String,
    targets: &[CodeTarget],
    mut operation: impl FnMut(&mut DumbPayload) -> Result<()>,
) -> Result<()> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    for target in targets {
        let path = payload_path(directory, target)?;
        let mut payload = DumbPayload::from_file(&path)
            .with_context(|| format!("failed to load payload '{}'", path))?;
        operation(&mut payload)?;
        payload
            .write_to_file(&path)
            .with_context(|| format!("failed to write payload '{}'", path))?;
    }
    Ok(())
}

fn create_payloads(directory: &String, targets: &[CodeTarget]) -> Result<()> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    for target in targets {
        let path = payload_path(directory, target)?;
        ensure!(
            !Path::new(&path).exists(),
            "payload '{}' already exists",
            path
        );
        if let Some(parent) = Path::new(&path).parent() {
            fs::create_dir_all(parent)?;
        }
        DumbPayload::new()?.write_to_file(&path)?;
    }
    Ok(())
}

fn get_commands(directory: &String, targets: &[CodeTarget]) -> Result<ResponseData> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    let mut lines = Vec::with_capacity(targets.len());
    for target in targets {
        let path = payload_path(directory, target)?;
        lines.push(format!(
            "{}:{}",
            path,
            DumbPayload::from_file(&path)?.command()?
        ));
    }
    Ok(ResponseData::Lines(lines))
}

fn get_expiry_raw(directory: &String, targets: &[CodeTarget]) -> Result<ResponseData> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    let mut lines = Vec::with_capacity(targets.len());
    for target in targets {
        let path = payload_path(directory, target)?;
        lines.push(format!(
            "{}:{}",
            path,
            DumbPayload::from_file(&path)?.expire_raw()?
        ));
    }
    Ok(ResponseData::Lines(lines))
}

fn get_expiry(directory: &String, targets: &[CodeTarget]) -> Result<ResponseData> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    let mut lines = Vec::with_capacity(targets.len());
    for target in targets {
        let path = payload_path(directory, target)?;
        let (relative, default, timestamp) = DumbPayload::from_file(&path)?.effective_expire()?;
        let mut line = format!("{path}: ");
        if relative {
            line.push_str(&format!("+{timestamp}"));
        } else {
            let time = chrono::DateTime::from_timestamp(timestamp, 0)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                        .to_string()
                })
                .unwrap_or_else(|| "Invalid time".into());
            line.push_str(&format!("{timestamp} ({time})"));
        }
        if default {
            line.push_str(" (default)");
        }
        lines.push(line);
    }
    Ok(ResponseData::Lines(lines))
}

fn get_data(directory: &String, targets: &[CodeTarget]) -> Result<ResponseData> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    let mut data = Vec::new();
    for target in targets {
        data.extend_from_slice(&DumbPayload::from_file(&payload_path(directory, target)?)?.data()?);
    }
    Ok(ResponseData::Bytes(data))
}

fn verify_payloads(
    directory: &String,
    targets: &[CodeTarget],
    key: &String,
) -> Result<ResponseData> {
    ensure!(!targets.is_empty(), "no payload targets specified");
    let mut lines = Vec::with_capacity(targets.len());
    for target in targets {
        let path = payload_path(directory, target)?;
        let line = match DumbPayload::from_file(&path)?.verify(key) {
            Ok(true) => format!("{path}: passed"),
            Ok(false) => format!("{path}: failed"),
            Err(e) => format!("{path}: failed: {e:#}"),
        };
        lines.push(line);
    }
    Ok(ResponseData::Lines(lines))
}

fn set_command_payload(
    directory: &String,
    targets: &[CodeTarget],
    command: PayloadCommand,
) -> Result<()> {
    for_each_payload(directory, targets, |payload| {
        match &command {
            PayloadCommand::Ok => payload.command_ok()?,
            PayloadCommand::InstallThis { apk_data } => {
                payload.command_install_this_apkdata(apk_data)?
            }
            PayloadCommand::FileExport => payload.command_file_export()?,
            PayloadCommand::FileImport => payload.command_file_import()?,
            PayloadCommand::SingBoxAdd { name, config_data } => {
                payload.command_singbox_add_data(name, config_data)?
            }
            PayloadCommand::SingBoxDel { name } => payload.command_singbox_del(name)?,
        }
        Ok(())
    })
}

fn events(clear: bool) -> Result<ResponseData> {
    let table = events::EVENTS_TABLE
        .get()
        .ok_or_else(|| anyhow!("events table has not been initialized"))?;
    let mut table = table
        .lock()
        .map_err(|_| anyhow!("events table lock poisoned"))?;

    if clear {
        table.clear().context("failed to clear events")?;
        return Ok(ResponseData::Ok);
    }

    let mut event_list = Vec::with_capacity(table.len() as usize);
    for index in 0..table.len() {
        match table
            .get(index)
            .with_context(|| format!("failed to read event {index}"))?
        {
            Some(event) => event_list.push(event),
            None => bail!("event at index {index} is missing"),
        }
    }
    Ok(ResponseData::Events(event_list))
}

fn dispatch_inner(directory: &str, command: Command) -> Result<ResponseData> {
    let directory = directory.to_owned();
    match command {
        Command::New { targets } => {
            create_payloads(&directory, &targets)?;
            Ok(ResponseData::Ok)
        }
        Command::GetCommand { targets } => get_commands(&directory, &targets),
        Command::SetCommandRaw { targets, command } => {
            for_each_payload(&directory, &targets, |payload| {
                payload.set_command(&command)?;
                Ok(())
            })?;
            Ok(ResponseData::Ok)
        }
        Command::GetData { targets } => get_data(&directory, &targets),
        Command::SetData { targets, data } => {
            for_each_payload(&directory, &targets, |payload| {
                payload.set_data(&data)?;
                Ok(())
            })?;
            Ok(ResponseData::Ok)
        }
        Command::GetExpiryRaw { targets } => get_expiry_raw(&directory, &targets),
        Command::SetExpiryRaw { targets, expiry } => {
            for_each_payload(&directory, &targets, |payload| {
                payload.set_expire_raw(&expiry)?;
                Ok(())
            })?;
            Ok(ResponseData::Ok)
        }
        Command::GetExpiry { targets } => get_expiry(&directory, &targets),
        Command::Sign { targets, key } => {
            for_each_payload(&directory, &targets, |payload| {
                payload.sign(&key)?;
                Ok(())
            })?;
            Ok(ResponseData::Ok)
        }
        Command::Verify { targets, key } => verify_payloads(&directory, &targets, &key),
        Command::CommandSet { targets, command } => {
            set_command_payload(&directory, &targets, command)?;
            Ok(ResponseData::Ok)
        }
        Command::CreateUsers { users } => {
            ensure!(!users.is_empty(), "no users specified");
            for user in &users {
                dumbutil::create_user(&directory, user)
                    .with_context(|| format!("failed to create user '{user}'"))?;
            }
            Ok(ResponseData::Ok)
        }
        Command::Events { clear } => events(clear),
        Command::OpenTcp { .. }
        | Command::CloseTcp { .. }
        | Command::ListTcp
        | Command::ListConnections => {
            bail!("tunnel commands must be dispatched by the async IPC server")
        }
    }
}

pub fn dispatch(directory: &str, command: Command) -> Result<ResponseData> {
    let _guard = OPERATION_LOCK
        .lock()
        .map_err(|_| anyhow!("server operation lock poisoned"))?;
    dispatch_inner(directory, command)
}
