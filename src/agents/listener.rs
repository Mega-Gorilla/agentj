//! The HTTP listener agentj-hook posts hook events to (see `agentj::protocol`).
//! Just enough HTTP for that: one POST a connection, answered with 204.
//!
//! Any page open in a browser on this computer can send requests here, too. So
//! only a request put the way agentj-hook puts it is read (see `hook_request`);
//! the rest are answered with 403 and dropped. This is no guard against other
//! programs on this computer, which can send whatever agentj-hook does.

use std::time::Duration;

use agentj::protocol::PORT;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::event::Event;
use super::model::Tool;

/// Request headers longer than this are not read.
const MAX_HEAD: usize = 64 * 1024;
/// Bodies longer than this are cut short (a hook event is a few hundred bytes).
const MAX_BODY: usize = 1 << 20;
/// A connection that sends nothing for this long is dropped.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

pub async fn serve() {
	let listener = match TcpListener::bind(("127.0.0.1", PORT)).await {
		Ok(l) => l,
		Err(e) => {
			log::error!("agent listener could not start on port {PORT}: {e}");
			return;
		}
	};
	log::info!("agent listener on 127.0.0.1:{PORT}");
	loop {
		match listener.accept().await {
			Ok((socket, _)) => {
				tokio::spawn(async move {
					if let Err(e) = connection(socket).await {
						log::debug!("hook connection: {e}");
					}
				});
			}
			Err(e) => log::warn!("accept failed: {e}"),
		}
	}
}

async fn read_some(socket: &mut TcpStream, buf: &mut Vec<u8>) -> std::io::Result<usize> {
	let mut chunk = [0u8; 8192];
	let n = tokio::time::timeout(READ_TIMEOUT, socket.read(&mut chunk))
		.await
		.map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "read timeout"))??;
	buf.extend_from_slice(&chunk[..n]);
	Ok(n)
}

async fn connection(mut socket: TcpStream) -> std::io::Result<()> {
	if let Some((tool, event)) = receive(&mut socket).await? {
		super::on_event(tool, event);
	}
	Ok(())
}

/// Read one request and answer it. None unless it is a hook's, with an event.
async fn receive(socket: &mut TcpStream) -> std::io::Result<Option<(Tool, Event)>> {
	let mut buf = Vec::with_capacity(4096);
	let body_at = loop {
		if read_some(socket, &mut buf).await? == 0 {
			return Ok(None);
		}
		if let Some(at) = head_end(&buf) {
			break at;
		}
		if buf.len() > MAX_HEAD {
			return Ok(None);
		}
	};
	let (tool, length) = match hook_request(&buf[..body_at]) {
		Ok(request) => request,
		Err(why) => {
			log::debug!("refused a request that is not from a hook: {why}");
			socket.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
			return Ok(None);
		}
	};
	while buf.len() < body_at + length {
		if read_some(socket, &mut buf).await? == 0 {
			break;
		}
	}
	socket.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;

	let body = &buf[body_at..(body_at + length).min(buf.len())];
	match serde_json::from_slice::<Event>(body) {
		Ok(event) => Ok(Some((tool, event))),
		Err(e) => {
			log::debug!("ignored a hook body that did not parse: {e}");
			Ok(None)
		}
	}
}

/// Where the body starts: after the blank line that ends the head.
fn head_end(buf: &[u8]) -> Option<usize> {
	buf.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
}

/// Which agent's hook sent the request with this head, and its Content-Length
/// (0 when missing, at most `MAX_BODY`); or why it is not from a hook.
///
/// What is asked for here, every agentj-hook since 0.1.0 has sent. A browser
/// cannot send it for a page: it adds an Origin to every POST, names the port
/// in Host (or the page's own host name, pointed at 127.0.0.1), and asks first,
/// with OPTIONS, before posting JSON to another site.
fn hook_request(head: &[u8]) -> Result<(Tool, usize), &'static str> {
	let head = String::from_utf8_lossy(head);
	let mut lines = head.lines();
	let mut request = lines.next().unwrap_or("").split_whitespace();
	if request.next() != Some("POST") {
		return Err("not a POST");
	}
	let tool = request.next().and_then(|path| path.strip_prefix('/')).and_then(Tool::named).ok_or("not an agent's path")?;

	let (mut host, mut json, mut length) = (false, false, None);
	for (name, value) in lines.filter_map(|l| l.split_once(':')) {
		let value = value.trim();
		match name.trim().to_ascii_lowercase().as_str() {
			"host" if value == "127.0.0.1" => host = true,
			"host" => return Err("another Host"),
			"content-type" if value.eq_ignore_ascii_case("application/json") => json = true,
			"content-type" => return Err("another Content-Type"),
			"content-length" => length = length.or(value.parse::<usize>().ok()),
			"origin" => return Err("sent by a web page (Origin)"),
			name if name.starts_with("sec-fetch-") => return Err("sent by a browser (Sec-Fetch-*)"),
			_ => {}
		}
	}
	if !host {
		return Err("no Host");
	}
	if !json {
		return Err("no Content-Type");
	}
	Ok((tool, length.unwrap_or(0).min(MAX_BODY)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_head_ends_at_the_blank_line() {
		assert_eq!(head_end(b"POST /claude HTTP/1.1\r\nA: b\r\n\r\n{}"), Some(31));
		assert_eq!(head_end(b"POST /claude HTTP/1.1\r\nA: b\r\n"), None);
	}

	/// The head agentj-hook 0.1.0 sends, and every one since. Hooks already
	/// installed go on sending it, so it must always be taken: do not change it
	/// along with agentj-hook, add the new head next to it.
	fn hook_head(path: &str, length: usize) -> String {
		format!(
			"POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
		)
	}

	/// `hook_head("/claude", 2)` with `from` replaced by `to`.
	fn changed(from: &str, to: &str) -> String {
		let head = hook_head("/claude", 2);
		assert!(head.contains(from), "{from:?}");
		head.replace(from, to)
	}

	#[test]
	fn a_hook_is_taken_with_its_agent_and_body_length() {
		assert_eq!(hook_request(hook_head("/claude", 12).as_bytes()), Ok((Tool::Claude, 12)));
		assert_eq!(hook_request(hook_head("/codex", 12).as_bytes()), Ok((Tool::Codex, 12)));
		assert_eq!(hook_request(hook_head("/claude", 99_999_999).as_bytes()), Ok((Tool::Claude, MAX_BODY)));
		assert_eq!(hook_request(changed("Content-Length: 2\r\n", "").as_bytes()), Ok((Tool::Claude, 0)));
		// the names of headers are the same in any case
		let head = changed("Host", "HOST").replace("Content-Type", "content-type").replace("Content-Length", "content-LENGTH");
		assert_eq!(hook_request(head.as_bytes()), Ok((Tool::Claude, 2)));
	}

	#[test]
	fn what_a_hook_does_not_send_is_refused() {
		for (from, to) in [
			("POST", "GET"),
			("POST", "OPTIONS"),
			("/claude", "/"),
			("/claude", "/gemini"),
			// a page of the web, a local file or a sandboxed frame, this very address
			("Connection", "Origin: https://example.com\r\nConnection"),
			("Connection", "origin: null\r\nConnection"),
			("Connection", "Origin: http://127.0.0.1:47811\r\nConnection"),
			("Connection", "Sec-Fetch-Site: cross-site\r\nConnection"),
			("Connection", "sec-fetch-mode: no-cors\r\nConnection"),
			// what a page can post to another site without asking first
			("application/json", "text/plain;charset=UTF-8"),
			("application/json", "application/x-www-form-urlencoded"),
			("application/json", "multipart/form-data; boundary=application/json"),
			("Content-Type: application/json\r\n", ""),
			// a browser names the port; a name of the page's own can point here
			("Host: 127.0.0.1", "Host: 127.0.0.1:47811"),
			("Host: 127.0.0.1", "Host: localhost"),
			("Host: 127.0.0.1", "Host: example.com"),
			("Host: 127.0.0.1", "Host: 127.0.0.1\r\nHost: example.com"),
			("Host: 127.0.0.1\r\n", ""),
		] {
			assert!(hook_request(changed(from, to).as_bytes()).is_err(), "{to:?} for {from:?}");
		}
		assert!(hook_request(b"\r\n\r\n").is_err());
	}

	/// What `receive` makes of `request` sent over a real connection, and the
	/// status line of its answer.
	async fn send(request: String) -> (Option<(Tool, Event)>, String) {
		let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
		let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
		let (mut socket, _) = listener.accept().await.unwrap();
		client.write_all(request.as_bytes()).await.unwrap();
		let got = receive(&mut socket).await.unwrap();
		let mut answer = [0u8; 256];
		let n = client.read(&mut answer).await.unwrap();
		let answer = String::from_utf8_lossy(&answer[..n]);
		(got, answer.lines().next().unwrap_or("").to_owned())
	}

	#[tokio::test]
	async fn an_event_gets_through_from_a_hook_only() {
		let body = r#"{"hook_event_name":"Stop","session_id":"Alpha01","ts":42}"#;
		let request = hook_head("/codex", body.len()) + body;

		let (got, answer) = send(request.clone()).await;
		let (tool, event) = got.expect("the hook's event");
		assert_eq!((tool, event.session_id.as_str(), event.ts), (Tool::Codex, "Alpha01", 42));
		assert_eq!(answer, "HTTP/1.1 204 No Content");

		let (got, answer) = send(request.replace("application/json", "text/plain")).await;
		assert!(got.is_none());
		assert_eq!(answer, "HTTP/1.1 403 Forbidden");
	}

	#[test]
	fn each_agent_has_its_path() {
		for tool in Tool::ALL {
			let path = agentj::protocol::path_for(tool.name());
			assert_eq!(path.strip_prefix('/').and_then(Tool::named), Some(tool));
		}
	}
}
