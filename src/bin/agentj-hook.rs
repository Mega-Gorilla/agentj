//! Hook command for Claude Code and Codex: forwards the hook event to the
//! AgentJ plugin running inside OpenDeck.
//!
//!   agentj-hook.exe claude   (Claude Code hook, event JSON on stdin)
//!   agentj-hook.exe codex    (Codex hook, event JSON on stdin)
//!
//! What it sends, and what it leaves out, is in `agentj::protocol`. It always
//! exits 0 and prints nothing, so it can never block, slow down or change
//! what the agent does, even when OpenDeck is not running.
#![windows_subsystem = "windows"]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agentj::protocol;

fn main() {
	// Never hang around, whatever happens with stdin or the socket.
	std::thread::spawn(|| {
		std::thread::sleep(Duration::from_secs(3));
		std::process::exit(0);
	});

	let path = protocol::path_for(&std::env::args().nth(1).unwrap_or_default());
	let mut input = Vec::new();
	let _ = std::io::stdin().take(64 << 20).read_to_end(&mut input);
	let Ok(serde_json::Value::Object(event)) = serde_json::from_slice::<serde_json::Value>(&input) else {
		return;
	};
	let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
	let Ok(body) = serde_json::to_vec(&protocol::trim(&event, ts)) else { return };

	let addr = SocketAddr::from(([127, 0, 0, 1], protocol::PORT));
	let Ok(mut socket) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return };
	let _ = socket.set_write_timeout(Some(Duration::from_millis(500)));
	let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
	// The plugin takes only requests with a head like this one, so that web
	// pages cannot send it events (`hook_request` in agents/listener.rs).
	let head = format!(
		"POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
		body.len()
	);
	if socket.write_all(head.as_bytes()).and_then(|_| socket.write_all(&body)).is_ok() {
		let mut reply = [0u8; 64];
		let _ = socket.read(&mut reply);
	}
}
