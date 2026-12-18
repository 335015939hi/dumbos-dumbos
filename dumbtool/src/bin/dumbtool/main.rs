mod cmd_createheaders;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use clap::Parser;
use clap::Subcommand;
use dumbtool::ipc;
use dumbtool::ipc::CodeTarget;
use dumbtool::ipc::Command;
use dumbtool::ipc::PayloadCommand;
use dumbtool::ipc::ResponseData;
use std::io::Read;
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser)]
struct Args {
    /// Unix domain socket used by dumbserver
    #[arg(long, global = true, default_value_os_t = ipc::default_socket_path())]
    socket: PathBuf,
    /// code name(s), optionally scoped to --user
    #[arg(short, long, global = true)]
    code: Option<Vec<String>>,
    /// user name(s); multiple users are applied to every code
    #[arg(short, long, global = true)]
    user: Option<Vec<String>>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    New,
    CmdGet,
    CmdSetRaw {
        command: String,
    },
    DataGet {
        #[arg(short, long, default_value = "-")]
        output: String,
    },
    DataSetRaw {
        #[arg(short, long, default_value = "-")]
        input: String,
    },
    ExpireGetRaw,
    ExpireSetRaw {
        expire: String,
    },
    ExpireGet,
    ExpireSet {
        #[arg(long, conflicts_with_all = ["timestamp", "relative"])]
        raw: Option<String>,
        #[arg(short, long, conflicts_with_all = ["raw", "relative"])]
        timestamp: Option<u64>,
        #[arg(short, long, conflicts_with_all = ["timestamp", "raw"])]
        relative: Option<i32>,
    },
    /// Sign payloads using the supplied Ed25519 private key (64 hex characters).
    Sign {
        #[arg(short, long)]
        key: String,
    },
    /// Verify payloads using the supplied Ed25519 public key (64 hex characters).
    Verify {
        #[arg(short, long)]
        key: String,
    },
    CommandSet {
        #[command(subcommand)]
        command: PayloadCommands,
    },
    CreateUser,
    /// Generate matching Ed25519 C key headers locally; dumbserver is not required.
    CreateKeyHeaders {
        /// Output directory (current directory by default)
        #[arg(short, long, default_value = ".")]
        directory: PathBuf,
    },
    Events {
        #[arg(long)]
        clear: bool,
    },
    /// Open a server-side TCP listener for a connected device.
    OpenTcp { username: String },
    /// Close the server-side TCP listener for a connected device.
    CloseTcp { username: String },
    /// List devices with an open TCP forward.
    ListTcp,
    /// List devices with an active WebSocket connection.
    ListConnections,
}

#[derive(Subcommand)]
enum PayloadCommands {
    Ok,
    InstallThis { apk: String },
    FileExport,
    FileImport,
    SingBoxAdd { name: String, data_file: String },
    SingBoxDel { name: String },
}

fn read_input(path: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    if path == "-" {
        std::io::stdin().read_to_end(&mut data)?;
    } else {
        data = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    }
    Ok(data)
}

fn write_output(path: &str, data: &[u8]) -> Result<()> {
    if path == "-" {
        std::io::stdout().write_all(data)?;
    } else {
        std::fs::write(path, data).with_context(|| format!("writing {path}"))?;
    }
    Ok(())
}

fn targets(codes: Option<Vec<String>>, users: Option<Vec<String>>) -> Result<Vec<CodeTarget>> {
    let codes = codes.unwrap_or_default();
    ensure!(!codes.is_empty(), "specify at least one --code");
    let users = users.unwrap_or_default();

    let mut targets = Vec::new();
    for code in codes {
        if users.is_empty() {
            targets.push(CodeTarget { code, user: None });
        } else {
            for user in &users {
                targets.push(CodeTarget {
                    code: code.clone(),
                    user: Some(user.clone()),
                });
            }
        }
    }
    Ok(targets)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let socket = args.socket.clone();
    let command = match args.command {
        Commands::OpenTcp { username } => Command::OpenTcp { user: username },
        Commands::CloseTcp { username } => Command::CloseTcp { user: username },
        Commands::ListTcp => Command::ListTcp,
        Commands::ListConnections => Command::ListConnections,
        Commands::Events { clear } => Command::Events { clear },
        Commands::CreateUser => {
            let users = args.user.unwrap_or_default();
            ensure!(!users.is_empty(), "specify at least one --user");
            Command::CreateUsers { users }
        }
        Commands::CreateKeyHeaders { directory } => {
            cmd_createheaders::main(&directory)?;
            return Ok(());
        }
        command => {
            let targets = targets(args.code, args.user)?;
            match command {
                Commands::New => Command::New { targets },
                Commands::CmdGet => Command::GetCommand { targets },
                Commands::CmdSetRaw { command } => Command::SetCommandRaw { targets, command },
                Commands::DataGet { output } => {
                    match ipc::call(&socket, Command::GetData { targets }).await? {
                        ResponseData::Bytes(data) => write_output(&output, &data)?,
                        _ => bail!("unexpected response from server"),
                    }
                    return Ok(());
                }
                Commands::DataSetRaw { input } => Command::SetData {
                    targets,
                    data: read_input(&input)?,
                },
                Commands::ExpireGetRaw => Command::GetExpiryRaw { targets },
                Commands::ExpireSetRaw { expire } => Command::SetExpiryRaw {
                    targets,
                    expiry: expire,
                },
                Commands::ExpireGet => Command::GetExpiry { targets },
                Commands::ExpireSet {
                    raw,
                    timestamp,
                    relative,
                } => {
                    let value = if let Some(raw) = raw {
                        raw
                    } else if let Some(timestamp) = timestamp {
                        timestamp.to_string()
                    } else if let Some(relative) = relative {
                        format!(":{relative}")
                    } else {
                        bail!("specify --raw, --timestamp, or --relative")
                    };
                    Command::SetExpiryRaw {
                        targets,
                        expiry: value,
                    }
                }
                Commands::Sign { key } => Command::Sign { targets, key },
                Commands::Verify { key } => Command::Verify { targets, key },
                Commands::CommandSet { command } => {
                    let command = match command {
                        PayloadCommands::Ok => PayloadCommand::Ok,
                        PayloadCommands::InstallThis { apk } => PayloadCommand::InstallThis {
                            apk_data: read_input(&apk)?,
                        },
                        PayloadCommands::FileExport => PayloadCommand::FileExport,
                        PayloadCommands::FileImport => PayloadCommand::FileImport,
                        PayloadCommands::SingBoxAdd { name, data_file } => {
                            PayloadCommand::SingBoxAdd {
                                name,
                                config_data: read_input(&data_file)?,
                            }
                        }
                        PayloadCommands::SingBoxDel { name } => PayloadCommand::SingBoxDel { name },
                    };
                    Command::CommandSet { targets, command }
                }
                _ => unreachable!(),
            }
        }
    };

    match ipc::call(&socket, command).await? {
        ResponseData::Ok => {}
        ResponseData::Lines(lines) => {
            for line in lines {
                println!("{line}");
            }
        }
        ResponseData::Bytes(data) => std::io::stdout().write_all(&data)?,
        ResponseData::Events(events) => {
            for event in events {
                println!("{event}");
            }
        }
    }
    Ok(())
}
