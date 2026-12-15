//! What the agents' own files say: session names (Claude Code's transcript
//! title, Codex's thread names) and whether Codex sends approval requests to
//! its automatic reviewer.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use crate::paths;

/// Newest `customTitle` in a Claude Code transcript from byte `offset` on, and
/// the offset to carry on from next time (after the last complete line). The
/// title can be anywhere in the file, so the first call reads all of it and
/// later calls only what was added.
pub fn claude_title(path: &Path, mut offset: u64) -> (Option<String>, u64) {
	let Ok(file) = std::fs::File::open(path) else { return (None, offset) };
	if file.metadata().map(|m| m.len()).unwrap_or(0) < offset {
		offset = 0; // replaced by a shorter file
	}
	let mut reader = BufReader::with_capacity(1 << 16, file);
	if reader.seek(SeekFrom::Start(offset)).is_err() {
		return (None, offset);
	}
	let mut title = None;
	let mut line = Vec::new();
	loop {
		line.clear();
		match reader.read_until(b'\n', &mut line) {
			Ok(n) if n > 0 && line.ends_with(b"\n") => offset += n as u64,
			_ => break, // end of file, or a line still being written
		}
		if line.windows(14).any(|w| w == b"\"custom-title\"")
			&& let Ok(value) = serde_json::from_slice::<serde_json::Value>(&line)
			&& value.get("type").and_then(|t| t.as_str()) == Some("custom-title")
			&& let Some(t) = value.get("customTitle").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty())
		{
			title = Some(t.to_owned());
		}
	}
	(title, offset)
}

/// Codex thread id -> latest thread name, from `session_index.jsonl`.
pub fn codex_names() -> HashMap<String, String> {
	std::fs::read_to_string(paths::codex_home().join("session_index.jsonl")).map(|text| codex_names_in(&text)).unwrap_or_default()
}

/// `codex_names` from the file's text: one JSON object a line, the later
/// line winning for a thread named more than once.
fn codex_names_in(text: &str) -> HashMap<String, String> {
	let mut names = HashMap::new();
	for line in text.lines() {
		let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
		if let (Some(id), Some(name)) = (v.get("id").and_then(|x| x.as_str()), v.get("thread_name").and_then(|x| x.as_str())) {
			names.insert(id.to_owned(), name.to_owned());
		}
	}
	names
}

/// Whether Codex's `config.toml` sends approval requests to the automatic
/// reviewer.
pub fn codex_auto_review() -> bool {
	std::fs::read_to_string(paths::codex_home().join("config.toml")).is_ok_and(|text| auto_review_in(&text))
}

/// Whether a Codex `config.toml` sends approval requests to the automatic
/// reviewer: top-level `approvals_reviewer = "auto_review"` (or its old name
/// "guardian_subagent"). The desktop app can also set this per thread, which
/// is not visible here.
fn auto_review_in(config: &str) -> bool {
	for line in config.lines().map(str::trim) {
		if line.starts_with('[') {
			break; // top-level keys end at the first table
		}
		if let Some((name, value)) = line.split_once('=')
			&& name.trim() == "approvals_reviewer"
		{
			let value = value.split('#').next().unwrap_or("").trim().trim_matches(['"', '\'']);
			return matches!(value, "auto_review" | "guardian_subagent");
		}
	}
	false
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_title_far_from_the_end_of_the_transcript_is_found() {
		let path = std::env::temp_dir().join(format!("agentj-title-test-{}.jsonl", std::process::id()));
		let filler = format!("{{\"type\":\"user\",\"text\":\"{}\"}}\n", "x".repeat(64 * 1024));
		let mut text = String::from("{\"type\":\"custom-title\",\"customTitle\":\"First\",\"sessionId\":\"s\"}\n");
		for _ in 0..40 {
			text.push_str(&filler); // well over 1 MiB after the title
		}
		std::fs::write(&path, &text).unwrap();

		let (title, offset) = claude_title(&path, 0);
		assert_eq!(title.as_deref(), Some("First"));
		assert_eq!(offset, text.len() as u64);

		// later calls read only what was added; a half-written line waits
		let more = "{\"type\":\"custom-title\",\"customTitle\":\"Second\"}\n{\"type\":\"custom-title\",\"customTitle\":\"Half";
		std::fs::write(&path, format!("{text}{more}")).unwrap();
		let (title, next) = claude_title(&path, offset);
		assert_eq!(title.as_deref(), Some("Second"));
		assert_eq!(next, offset + more.find('\n').unwrap() as u64 + 1);
		assert_eq!(claude_title(&path, next), (None, next));

		// a file replaced by a shorter one is read again from the start
		std::fs::write(&path, "{\"type\":\"custom-title\",\"customTitle\":\"Third\"}\n").unwrap();
		assert_eq!(claude_title(&path, next).0.as_deref(), Some("Third"));
		let _ = std::fs::remove_file(&path);
		assert_eq!(claude_title(&path, 7), (None, 7));
	}

	#[test]
	fn the_latest_codex_thread_name_wins() {
		let text = r#"{"id":"a","thread_name":"first"}
not json
{"id":"b","thread_name":"other"}
{"id":"a","thread_name":"renamed"}
{"id":"c"}"#;
		let names = codex_names_in(text);
		assert_eq!(names.len(), 2);
		assert_eq!(names["a"], "renamed");
		assert_eq!(names["b"], "other");
	}

	#[test]
	fn codex_config_says_who_reviews() {
		assert!(auto_review_in("model = \"x\"\napprovals_reviewer = \"guardian_subagent\"\n[profiles.a]\n"));
		assert!(auto_review_in("approvals_reviewer = 'auto_review' # mine"));
		assert!(!auto_review_in("approvals_reviewer = \"user\""));
		assert!(!auto_review_in("approval_policy = \"on-request\"\n[profiles.a]\napprovals_reviewer = \"auto_review\""));
	}
}
