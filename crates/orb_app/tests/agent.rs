//! `spider-orb mcp` as an agent starts it: the real program, over its stdin and stdout.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use orb_fixture::{Fixture, Page};
use serde_json::{Value, json};

#[test]
fn the_program_serves_an_agent_and_closes_up_after_it() {
    let fixture = Fixture::start();
    fixture.page("https://example.com/", Page::new("Example"));
    let mut program = Command::new(env!("CARGO_BIN_EXE_spider-orb"))
        .arg("mcp")
        .env("SPIDER_API_KEY", fixture.key())
        .env("SPIDER_ORB_SERVER", fixture.url())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = program.stdin.take().unwrap();
    let mut output = BufReader::new(program.stdout.take().unwrap()).lines();
    let mut ask = |method: &str, params: Value| -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        writeln!(input, "{message}").unwrap();
        let line = output.next().unwrap().unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    };
    let hello = ask("initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(hello["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    let opened = ask(
        "tools/call",
        json!({ "name": "open_session", "arguments": { "url": "https://example.com/" } }),
    );
    let text = opened["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Title: Example"), "{text}");
    assert_eq!(fixture.open_sockets(), 1);

    // The agent goes away without closing its session.
    drop(input);
    assert!(program.wait().unwrap().success());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while fixture.open_sockets() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the session stayed open"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
