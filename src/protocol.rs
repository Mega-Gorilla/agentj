//! How a hook event gets from agentj-hook.exe to the plugin.
//!
//! The hook command posts one JSON object over HTTP to `127.0.0.1:PORT`, at
//! `/claude` or `/codex`. The object holds only the fields in `FORWARDED`,
//! plus what the hook command works out itself:
//! - `ts`: when the hook ran (ms since the Unix epoch);
//! - `call`: a hash of the tool input, never the input itself, so that the
//!   plugin can tell which tool call an approval request is for;
//! - `background_tasks`: Claude Code's Stop only, each task cut down to its
//!   type and status (no commands, no descriptions).
//!
//! Hooks already installed keep running the agentj-hook.exe they were set up
//! with, so a plugin must go on reading what older hook commands send.

use serde_json::{Map, Value, json};

/// The port the plugin listens on, on 127.0.0.1 only.
pub const PORT: u16 = 47811;

/// The agents, as named on agentj-hook's command line and in the path it
/// posts to (`/claude`, `/codex`).
pub const CLAUDE: &str = "claude";
pub const CODEX: &str = "codex";

/// The fields of a hook event passed on as they are.
pub const FORWARDED: &[&str] = &[
	"hook_event_name",
	"session_id",
	"cwd",
	"transcript_path",
	"notification_type",
	"source",
	"session_title",
	"agent_id",
	"agent_type",
	"tool_use_id",
	"tool_name",
	"turn_id",
	"prompt_id",
];

/// The path agentj-hook posts to for the agent named on its command line.
/// Anything but "codex" is Claude Code, the first agent it was made for.
pub fn path_for(agent: &str) -> String {
	let agent = if agent.eq_ignore_ascii_case(CODEX) { CODEX } else { CLAUDE };
	format!("/{agent}")
}

/// What agentj-hook sends for `event`, run at `ts`.
pub fn trim(event: &Map<String, Value>, ts: u64) -> Map<String, Value> {
	let mut out = Map::new();
	for key in FORWARDED {
		if let Some(value) = event.get(*key).filter(|v| !v.is_null()) {
			out.insert((*key).to_owned(), value.clone());
		}
	}
	out.insert("ts".to_owned(), ts.into());
	if let Some(call) = call_hash(event) {
		out.insert("call".to_owned(), call.into());
	}
	if let Some(tasks) = background_tasks(event) {
		out.insert("background_tasks".to_owned(), tasks);
	}
	out
}

/// FNV-1a: the same input must hash the same in every hook process.
fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
	bytes.iter().fold(hash, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Hash a JSON value so that the order of an object's keys does not matter.
fn hash_value(hash: u64, value: &Value) -> u64 {
	match value {
		Value::Object(map) => {
			let mut keys: Vec<&String> = map.keys().collect();
			keys.sort();
			keys.into_iter().fold(fnv1a(hash, b"{"), |h, key| hash_value(fnv1a(fnv1a(h, key.as_bytes()), b":"), &map[key]))
		}
		Value::Array(items) => items.iter().fold(fnv1a(hash, b"["), |h, item| fnv1a(hash_value(h, item), b",")),
		other => fnv1a(hash, other.to_string().as_bytes()),
	}
}

/// A hash that is the same for the PreToolUse, PermissionRequest and
/// PostToolUse of one tool call. The command alone when there is one: Codex
/// adds fields to the approval request's input that the others do not have.
/// Never 0, which means "unknown" to the plugin.
fn call_hash(event: &Map<String, Value>) -> Option<u64> {
	let input = event.get("tool_input").filter(|v| !v.is_null())?;
	let seed = 0xcbf2_9ce4_8422_2325;
	let hash = match input.get("command").filter(|v| !v.is_null()) {
		Some(command) => hash_value(seed, command),
		None => {
			let name = event.get("tool_name").and_then(Value::as_str).unwrap_or("");
			hash_value(fnv1a(seed, name.as_bytes()), input)
		}
	};
	Some(hash.max(1))
}

/// Claude Code's Stop: the background tasks still in flight, each cut down to
/// its type and status. None when the event has no such list (other events,
/// Codex, older Claude Code).
fn background_tasks(event: &Map<String, Value>) -> Option<Value> {
	let tasks = event.get("background_tasks")?.as_array()?;
	let keep = |task: &Value, key: &str| task.get(key).filter(|v| v.is_string()).cloned().unwrap_or_default();
	Some(tasks.iter().map(|t| json!({ "type": keep(t, "type"), "status": keep(t, "status") })).collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn event(json: &str) -> Map<String, Value> {
		let Value::Object(event) = serde_json::from_str(json).unwrap() else { panic!("not an object") };
		event
	}

	fn hash(json: &str) -> Option<u64> {
		call_hash(&event(json))
	}

	#[test]
	fn only_the_forwarded_fields_go_with_the_time_and_hash() {
		let sent = trim(
			&event(
				r#"{"hook_event_name":"PreToolUse","session_id":"s","tool_use_id":"t1","tool_name":"Bash","turn_id":"t","prompt_id":"p",
				"tool_input":{"command":"cat secret.txt"},"prompt":"private","reason":"other","cwd":null}"#,
			),
			42,
		);
		let keys: Vec<&str> = sent.keys().map(String::as_str).collect();
		assert_eq!(keys, ["hook_event_name", "session_id", "tool_use_id", "tool_name", "turn_id", "prompt_id", "ts", "call"]);
		assert_eq!(sent["ts"], 42);
		assert!(!serde_json::to_string(&sent).unwrap().contains("secret"));
	}

	#[test]
	fn the_path_names_the_agent() {
		assert_eq!(path_for("codex"), "/codex");
		assert_eq!(path_for("Codex"), "/codex");
		assert_eq!(path_for("claude"), "/claude");
		assert_eq!(path_for(""), "/claude"); // the first hook commands had no argument
	}

	#[test]
	fn background_tasks_keep_only_their_type_and_status() {
		let stop = event(
			r#"{"hook_event_name":"Stop","background_tasks":[
				{"id":"t1","type":"shell","status":"running","description":"build","command":"cargo build --secret"},
				{"id":"t2","type":"subagent","status":"running","description":"look up docs","agent_type":"Explore"}]}"#,
		);
		assert_eq!(
			background_tasks(&stop),
			Some(json!([{ "type": "shell", "status": "running" }, { "type": "subagent", "status": "running" }]))
		);
		assert_eq!(background_tasks(&event(r#"{"hook_event_name":"Stop","background_tasks":[]}"#)), Some(json!([])));
		assert_eq!(background_tasks(&event(r#"{"hook_event_name":"Stop"}"#)), None);
	}

	#[test]
	fn one_call_hashes_the_same_in_every_event() {
		let pre = hash(r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"gh api x"}}"#);
		// Codex adds a description to the approval request, and key order may differ
		let ask =
			hash(r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"description":"why","command":"gh api x"}}"#);
		assert!(pre.is_some());
		assert_eq!(pre, ask);
		assert_ne!(pre, hash(r#"{"tool_name":"Bash","tool_input":{"command":"gh api y"}}"#));
	}

	#[test]
	fn tools_without_a_command_hash_name_and_input() {
		let edit = hash(r#"{"tool_name":"Edit","tool_input":{"file_path":"a","old_string":"x","new_string":"y"}}"#);
		assert_eq!(edit, hash(r#"{"tool_name":"Edit","tool_input":{"old_string":"x","new_string":"y","file_path":"a"}}"#));
		assert_ne!(edit, hash(r#"{"tool_name":"Write","tool_input":{"file_path":"a","old_string":"x","new_string":"y"}}"#));
		assert_eq!(hash(r#"{"hook_event_name":"Stop"}"#), None);
	}
}
