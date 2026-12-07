use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn health(runtime: &Path) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_nixpresence"))
        .args(["status", "health"])
        .env("XDG_RUNTIME_DIR", runtime)
        .env("XDG_CONFIG_HOME", runtime.join("config"))
        .env("XDG_STATE_HOME", runtime.join("state"))
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn reports_missing_and_responding_sockets_without_publishing() {
    let runtime = tempfile::tempdir().unwrap();
    assert_eq!(health(runtime.path()), "unavailable\n");
    let listener = UnixListener::bind(runtime.path().join("nixpresence.sock")).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert_eq!(request, "ping\n");
            socket.write_all(b"ok\n").unwrap();
        });
        assert_eq!(health(runtime.path()), "running\n");
    });
}

#[test]
fn returns_when_an_ipc_peer_does_not_respond() {
    let runtime = tempfile::tempdir().unwrap();
    // A listener that never accepts keeps the socket open but gives no reply.
    let _listener = UnixListener::bind(runtime.path().join("nixpresence.sock")).unwrap();
    let start = Instant::now();
    assert_eq!(health(runtime.path()), "unavailable\n");
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn configure_ipc(runtime: &Path, socket: &Path, enabled: bool) {
    let config = runtime.join("config/nixpresence");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        format!(
            "[ipc]\nenabled = {enabled}\nsocket = {:?}\n",
            socket.to_str().unwrap()
        ),
    )
    .unwrap();
}

#[test]
fn configured_socket_takes_precedence_over_default() {
    let runtime = tempfile::tempdir().unwrap();
    let socket = runtime.path().join("custom.sock");
    configure_ipc(runtime.path(), &socket, true);
    let competing = UnixListener::bind(runtime.path().join("nixpresence.sock")).unwrap();
    competing.set_nonblocking(true).unwrap();
    let listener = UnixListener::bind(socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(4);
            let (mut socket, _) = loop {
                match listener.accept() {
                    Ok(client) => break client,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "health missed configured socket");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert_eq!(request, "ping\n");
            socket.write_all(b"ok\n").unwrap();
        });
        assert_eq!(health(runtime.path()), "running\n");
        worker.join().unwrap();
    });
    assert_eq!(
        competing.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn disabled_ipc_does_not_probe_either_socket() {
    let runtime = tempfile::tempdir().unwrap();
    let socket = runtime.path().join("disabled.sock");
    configure_ipc(runtime.path(), &socket, false);
    let default = UnixListener::bind(runtime.path().join("nixpresence.sock")).unwrap();
    let configured = UnixListener::bind(socket).unwrap();
    assert_eq!(health(runtime.path()), "unavailable\n");
    for listener in [default, configured] {
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
