use super::AppState;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::time::timeout;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dry_run: bool,
}

fn same_user(stream: &UnixStream) -> io::Result<()> {
    if stream.peer_cred()?.uid() == unsafe { libc::geteuid() } { Ok(()) }
    else { Err(io::Error::new(ErrorKind::PermissionDenied, "audit peer has another UID")) }
}

fn beside(db: &Path, suffix: &str) -> std::path::PathBuf {
    let mut path = db.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

pub(crate) async fn request(db: &Path, dry_run: bool) -> Result<usize, String> {
    let path = beside(db, ".audit.sock");
    timeout(Duration::from_secs(295), async {
        let mut stream = UnixStream::connect(&path).await.map_err(|e| format!("{}: {e}", path.display()))?;
        same_user(&stream).map_err(|e| e.to_string())?;
        let request = serde_json::to_vec(&Request { dry_run }).map_err(|e| e.to_string())?;
        stream.write_all(&request).await.map_err(|e| e.to_string())?;
        stream.shutdown().await.map_err(|e| e.to_string())?;
        let mut reply = Vec::new();
        stream.take(8193).read_to_end(&mut reply).await.map_err(|e| e.to_string())?;
        if reply.len() > 8192 { return Err("audit reply too long".into()); }
        serde_json::from_slice::<Result<usize,String>>(&reply).map_err(|e| format!("audit reply: {e}"))?
    }).await.map_err(|_| "Triage audit timed out".to_owned())?
}

async fn bind(db: &Path) -> io::Result<(fs::File, UnixListener)> {
    let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(beside(db, ".audit.lock"))?;
    if !lock.metadata()?.is_file() { return Err(io::Error::other("invalid audit lock")); }
    lock.try_lock().map_err(io::Error::other)?;
    let path = beside(db, ".audit.sock");
    match fs::symlink_metadata(&path) {
        Ok(info) if info.file_type().is_socket() && info.uid() == unsafe { libc::geteuid() } => {
            match UnixStream::connect(&path).await {
                Ok(_) => return Err(io::Error::new(ErrorKind::AddrInUse, "audit socket is in use")),
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(&path)?,
                Err(e) => return Err(e),
            }
        }
        Ok(_) => return Err(io::Error::other("refusing to replace a non-owned socket or file")),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((lock, listener))
}

async fn read_request(stream: &mut UnixStream) -> Result<Request, String> {
    let mut bytes = Vec::new();
    timeout(Duration::from_secs(3), stream.take(129).read_to_end(&mut bytes)).await
        .map_err(|_| "audit request timed out".to_owned())?.map_err(|e| e.to_string())?;
    if bytes.len() > 128 { return Err("audit request too long".into()); }
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid audit request: {e}"))
}

pub(super) async fn start(state: Arc<AppState>) -> io::Result<()> {
    let db = state.db.path();
    if db == Path::new(":memory:") || db.as_os_str().is_empty() { return Ok(()); }
    let (lock, listener) = bind(db).await?;
    tokio::spawn(async move {
        let _lock = lock;
        loop {
            let (mut stream, _) = match listener.accept().await {
                Ok(peer) => peer,
                Err(error) => { eprintln!("triage: accept audit connection: {error}"); break; }
            };
            if same_user(&stream).is_err() { continue; }
            let answer = match read_request(&mut stream).await {
                Ok(Request { dry_run }) => {
                    let state = Arc::clone(&state);
                    tokio::task::spawn_blocking(move || {
                        let written = crate::cards::run_audit(&state.db, &state.launch, dry_run)?;
                        if written != 0 { let _ = state.bus.send(state.db.version().map_err(|e| e.to_string())?); }
                        Ok(written)
                    }).await.unwrap_or_else(|e| Err(format!("audit stopped: {e}")))
                }
                Err(e) => Err(e),
            };
            if let Ok(bytes) = serde_json::to_vec(&answer) {
                let _ = timeout(Duration::from_secs(3), stream.write_all(&bytes)).await;
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ompsdk_audit_refuses_missing_extra_or_oversized_input() {
        for bytes in [b"{}".as_slice(), b"{\"dry_run\":false,\"sid\":\"x\"}", b"{\"dry_run\":0}", &[b' '; 129]] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            client.write_all(bytes).await.unwrap();
            client.shutdown().await.unwrap();
            assert!(read_request(&mut server).await.is_err());
        }
    }

    #[tokio::test]
    async fn ompsdk_audit_keeps_existing_files_and_the_active_listener() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let db = dir.join("triage.db");
        let endpoint = beside(&db, ".audit.sock");
        fs::write(&endpoint,b"keep me").unwrap();
        assert!(bind(&db).await.is_err());
        assert_eq!(fs::read(&endpoint).unwrap(),b"keep me");
        fs::remove_file(&endpoint).unwrap();
        let (lock, listener) = bind(&db).await.unwrap();
        assert_eq!(fs::metadata(&endpoint).unwrap().mode() & 0o777,0o600);
        assert!(bind(&db).await.is_err());
        let client = UnixStream::connect(&endpoint).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        assert!(same_user(&server).is_ok());
        drop((server, client, listener, lock));
        drop(bind(&db).await.unwrap());
        fs::remove_dir_all(dir).unwrap();
    }
}
