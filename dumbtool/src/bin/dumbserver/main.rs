mod dumbcode;
mod dumbupload;
mod dumbwebsocket;
mod ipc;
mod operations;
mod server;
mod ui;

use clap::Parser;
use dumbtool::consts;
use dumbtool::ipc as ipc_protocol;
use std::sync::OnceLock;

#[derive(Parser)]
struct Args {
    /// run in headless mode
    #[arg(long)]
    headless: bool,
    /// directory for DumbOS data
    #[arg(short, long, default_value = consts::CODE_FILE_PATH)]
    directory: String,
    /// HTTP port
    #[arg(short, long, default_value = "8080")]
    port: u32,
    /// Unix domain socket used by dumbtool
    #[arg(long, default_value_os_t = ipc_protocol::default_socket_path())]
    socket: std::path::PathBuf,
}

pub static FJALL_DB: OnceLock<fjall::Database> = OnceLock::new();
pub static DIRECTORY: OnceLock<String> = OnceLock::new();

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let directory = args.directory;
    let socket = args.socket;
    let headless = args.headless;
    let port = args.port;

    std::fs::create_dir_all(&directory).expect("failed to create data directory");

    let database = fjall::Database::builder(format!("{directory}/{}", consts::FJALL_DB_FILENAME))
        .open()
        .expect("failed to open database");
    if FJALL_DB.set(database).is_err() {
        panic!("FJALL_DB was initialized more than once");
    }
    if DIRECTORY.set(directory.clone()).is_err() {
        panic!("DIRECTORY was initialized more than once");
    }

    server::main(headless, directory, port, socket).await;
}
