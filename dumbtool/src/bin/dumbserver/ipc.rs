use dumbtool::ipc;
use dumbtool::ipc::IPC_VERSION;
use dumbtool::ipc::Request;
use dumbtool::ipc::Response;
use dumbtool::ipc::{Command, ResponseData};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::path::PathBuf;
use tokio::net::UnixListener;

struct SocketCleanup(PathBuf);

impl Drop for SocketCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub struct BoundSocket {
    listener: UnixListener,
    _cleanup: SocketCleanup,
}

pub async fn bind(socket_path: &Path) -> anyhow::Result<BoundSocket> {
    if let Some(parent) = socket_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent).await?;
    }

    if let Ok(metadata) = tokio::fs::symlink_metadata(socket_path).await {
        anyhow::ensure!(
            metadata.file_type().is_socket(),
            "refusing to replace non-socket {}",
            socket_path.display()
        );

        match tokio::net::UnixStream::connect(socket_path).await {
            Ok(_) => anyhow::bail!(
                "another dumbserver is already listening on {}",
                socket_path.display()
            ),
            Err(e)
                if e.kind() == std::io::ErrorKind::ConnectionRefused
                    || e.kind() == std::io::ErrorKind::NotFound =>
            {
                tokio::fs::remove_file(socket_path).await?;
            }
            Err(e) => {
                return Err(anyhow::Error::new(e).context(format!(
                    "checking existing socket {}",
                    socket_path.display()
                )));
            }
        }
    }

    // Apply restrictive permissions at bind time, not only after creating
    // the pathname. This avoids a brief world-accessible socket on /tmp.
    let previous_umask = unsafe { libc::umask(0o077) };
    let bind_result = UnixListener::bind(socket_path);
    unsafe { libc::umask(previous_umask) };
    let listener = bind_result?;

    let cleanup = SocketCleanup(socket_path.to_path_buf());
    use std::os::unix::fs::PermissionsExt;
    tokio::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600)).await?;

    Ok(BoundSocket {
        listener,
        _cleanup: cleanup,
    })
}

pub async fn serve(bound: BoundSocket, directory: String) -> anyhow::Result<()> {
    let BoundSocket { listener, _cleanup } = bound;

    loop {
        let (mut stream, _) = listener.accept().await?;
        let directory = directory.clone();

        tokio::spawn(async move {
            let result: anyhow::Result<()> = async {
                let request: Request = ipc::read_frame(&mut stream).await?;
                let request_id = request.request_id;
                let result = if request.version != IPC_VERSION {
                    Err(format!("unsupported IPC version {}", request.version))
                } else {
                    let operation: anyhow::Result<ResponseData> = match request.command {
                        Command::OpenTcp { user } => {
                            super::dumbwebsocket::open_tcp(&user).await
                        }
                        Command::CloseTcp { user } => {
                            super::dumbwebsocket::close_tcp(&user).await
                        }
                        Command::ListTcp => super::dumbwebsocket::list_tcp().await,
                        Command::ListConnections => {
                            super::dumbwebsocket::list_connections()
                        }
                        command => {
                            tokio::task::spawn_blocking(move || {
                                super::operations::dispatch(&directory, command)
                            })
                            .await
                            .map_err(|e| anyhow::anyhow!("operation task failed: {e}"))?
                        }
                    };
                    operation.map_err(|e| format!("{e:#}"))
                };

                let response = Response {
                    version: IPC_VERSION,
                    request_id,
                    result,
                };
                ipc::write_frame(&mut stream, &response).await?;
                Ok(())
            }
            .await;

            if let Err(error) = result {
                eprintln!("IPC connection error: {error:#}");
            }
        });
    }
}
