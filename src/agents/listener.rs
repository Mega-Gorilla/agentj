//! The HTTP listener agentj-hook posts hook events to (see `agentj::protocol`).
//! Just enough HTTP for that: one POST a connection, answered with 204.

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
	let mut buf = Vec::with_capacity(4096);
	let body_at = loop {
		if read_some(&mut socket, &mut buf).await? == 0 {
			return Ok(());
		}
		if let Some(at) = head_end(&buf) {
			break at;
		}
		if buf.len() > MAX_HEAD {
			return Ok(());
		}
	};
	let (path, length) = request_line_and_length(&buf[..body_at]);
	while buf.len() < body_at + length {
		if read_some(&mut socket, &mut buf).await? == 0 {
			break;
		}
	}
	socket.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;

	let Some(tool) = path.strip_prefix('/').and_then(Tool::named) else { return Ok(()) };
	let body = &buf[body_at..(body_at + length).min(buf.len())];
	match serde_json::from_slice::<Event>(body) {
		Ok(event) => super::on_event(tool, event),
		Err(e) => log::debug!("ignored a hook body that did not parse: {e}"),
	}
	Ok(())
}

/// Where the body starts: after the blank line that ends the head.
fn head_end(buf: &[u8]) -> Option<usize> {
	buf.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
}

/// The request's path and its Content-Length (0 when missing, at most
/// `MAX_BODY`), from its head.
fn request_line_and_length(head: &[u8]) -> (String, usize) {
	let head = String::from_utf8_lossy(head);
	let mut lines = head.lines();
	let path = lines.next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("").to_owned();
	let length = lines
		.find_map(|l| {
			let (name, value) = l.split_once(':')?;
			name.trim().eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().ok())?
		})
		.unwrap_or(0)
		.min(MAX_BODY);
	(path, length)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_head_ends_at_the_blank_line() {
		assert_eq!(head_end(b"POST /claude HTTP/1.1\r\nA: b\r\n\r\n{}"), Some(31));
		assert_eq!(head_end(b"POST /claude HTTP/1.1\r\nA: b\r\n"), None);
	}

	#[test]
	fn the_path_and_body_length_come_from_the_head() {
		let head = b"POST /codex HTTP/1.1\r\nHost: 127.0.0.1\r\ncontent-LENGTH: 12\r\n\r\n";
		assert_eq!(request_line_and_length(head), ("/codex".to_owned(), 12));
		assert_eq!(request_line_and_length(b"POST /claude HTTP/1.1\r\n\r\n"), ("/claude".to_owned(), 0));
		assert_eq!(request_line_and_length(b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").1, MAX_BODY);
		assert_eq!(request_line_and_length(b"\r\n\r\n"), (String::new(), 0));
	}

	#[test]
	fn each_agent_has_its_path() {
		for tool in Tool::ALL {
			let path = agentj::protocol::path_for(tool.name());
			assert_eq!(path.strip_prefix('/').and_then(Tool::named), Some(tool));
		}
	}
}
