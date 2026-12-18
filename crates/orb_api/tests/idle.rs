//! Connections that say nothing. This is a test program of its own because it uses
//! many file handles, which tests running beside it would miss.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use orb_core::{Config, Sessions};

#[test]
fn idle_connections_do_not_lock_the_api() {
    let sessions = Sessions::new(Config::new("test-key-not-real")).unwrap();
    let api = orb_api::serve(sessions, 0).unwrap();
    let idle: Vec<_> = (0..40)
        .map(|_| TcpStream::connect(api.addr()).unwrap())
        .collect();

    // Every place is taken. The idle connections are dropped when their time is up,
    // and this call, which waited behind them, is answered.
    let mut stream = TcpStream::connect(api.addr()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let request = format!(
        "GET /v1/sessions HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
        api.addr(),
        api.token()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    drop(idle);
}
