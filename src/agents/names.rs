//! What the agents' own files say: session names (Claude Code's transcript
//! title, Codex's thread names), which session started a Claude Code one, and
//! whether Codex sends approval requests to its automatic reviewer (the config
//! file, and each thread's transcript).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Component, Path, Prefix};

use super::session::TurnReviewer;
use crate::paths;

/// What a part of a Claude Code transcript says.
#[derive(Debug, PartialEq)]
pub struct ClaudeRead {
	/// The newest `customTitle`.
	pub title: Option<String>,
	/// The id of the session that started this one.
	pub parent: Option<String>,
	/// Where to carry on next time: after the last complete line.
	pub read_to: u64,
}

/// Whether `path`, which a hook event named, is a transcript in an agent's own
/// folder (`home`). Anything that can reach the listener can name a path, and
/// opening one on a network share, or a device, connects to it: so this goes
/// by the path alone, and nothing else is opened.
fn is_transcript(path: &Path, home: &Path) -> bool {
	let (Some(path_parts), Some(home_parts)) = (parts(path), parts(home)) else { return false };
	path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
		&& home_parts.len() > 2
		&& path_parts.len() > home_parts.len()
		&& path_parts.starts_with(&home_parts)
}

/// The parts of a full path, as Windows compares them: `C:\x` and `\\?\C:\X`
/// (as Codex writes it) are the same. None for a path that is not full, goes
/// up (`..`), or names a device or a data stream.
fn parts(path: &Path) -> Option<Vec<String>> {
	let mut parts = Vec::new();
	for part in path.components() {
		parts.push(match part {
			Component::Prefix(p) => match p.kind() {
				Prefix::Disk(d) | Prefix::VerbatimDisk(d) => char::from(d).to_lowercase().to_string(),
				Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
					format!(r"\\{}\{}", server.to_str()?, share.to_str()?).to_lowercase()
				}
				Prefix::Verbatim(_) | Prefix::DeviceNS(_) => return None,
			},
			Component::RootDir => String::new(),
			Component::Normal(name) => name.to_str().filter(|n| !n.contains([':', '/']) && *n != "..")?.to_lowercase(),
			Component::CurDir | Component::ParentDir => return None,
		});
	}
	// a drive or share, and its root
	(parts.len() >= 2 && !parts[0].is_empty() && parts[1].is_empty()).then_some(parts)
}

/// Read the transcript of Claude Code session `id` from byte `offset` on. The
/// title can be anywhere in the file, so the first call reads all of it and
/// later calls only what was added.
pub fn claude_transcript(path: &Path, id: &str, offset: u64) -> ClaudeRead {
	if !is_transcript(path, &paths::claude_home()) {
		return ClaudeRead { title: None, parent: None, read_to: offset };
	}
	claude_from(path, id, offset)
}

fn claude_from(path: &Path, id: &str, mut offset: u64) -> ClaudeRead {
	let Ok(file) = std::fs::File::open(path) else { return ClaudeRead { title: None, parent: None, read_to: offset } };
	if file.metadata().map(|m| m.len()).unwrap_or(0) < offset {
		offset = 0; // replaced by a shorter file
	}
	let (mut title, mut parent) = (None, None);
	let read_to = each_line(&file, offset, |line| {
		parent = started_by(line, id).or(parent.take());
		if line.windows(14).any(|w| w == b"\"custom-title\"")
			&& let Ok(value) = serde_json::from_slice::<serde_json::Value>(line)
			&& value.get("type").and_then(|t| t.as_str()) == Some("custom-title")
			&& let Some(t) = value.get("customTitle").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty())
		{
			title = Some(t.to_owned());
		}
	});
	ClaudeRead { title, parent, read_to: read_to.unwrap_or(offset) }
}

/// The session that started session `id`, if a line of its transcript says so:
/// Claude Code writes, first of all and again when it compacts, which sessions
/// one comes from. Of those only the one that launched this very session
/// counts: a fork's record also has who launched the session it was forked
/// from. This is Claude Code's own format, which may change: then the parent
/// is just not known.
fn started_by(line: &[u8], id: &str) -> Option<String> {
	// the type comes first; most lines are long and of other types
	let start = &line[..line.len().min(256)];
	if !start.windows(14).any(|w| w == b"\"derived-from\"") {
		return None;
	}
	let value = serde_json::from_slice::<serde_json::Value>(line).ok()?;
	if value.get("type")?.as_str()? != "derived-from" {
		return None;
	}
	let text = |entry: &serde_json::Value, key: &str| entry.get(key).and_then(|v| v.as_str()).map(str::to_owned);
	value
		.get("sessions")?
		.as_array()?
		.iter()
		.filter(|e| text(e, "via").as_deref() == Some("launch") && text(e, "started").as_deref() == Some(id))
		.find_map(|e| text(e, "id").filter(|parent| parent != id))
}

/// Hand each complete line from byte `offset` on to `read`. Returns the offset
/// after the last one: a line still being written waits for the next time.
fn each_line(file: &std::fs::File, mut offset: u64, mut read: impl FnMut(&[u8])) -> std::io::Result<u64> {
	let mut reader = BufReader::with_capacity(1 << 16, file);
	reader.seek(SeekFrom::Start(offset))?;
	let mut line = Vec::new();
	loop {
		line.clear();
		let n = reader.read_until(b'\n', &mut line)?;
		if !line.ends_with(b"\n") {
			return Ok(offset);
		}
		offset += n as u64;
		read(&line);
	}
}

/// What a Codex transcript says of its newest turn.
#[derive(Clone, Debug, PartialEq)]
pub enum Reviewer {
	/// Who answers its approval requests.
	Of(TurnReviewer),
	/// It does not say, or could not be read.
	Unknown,
}

/// How much of the end of a Codex transcript is searched the first time, one
/// step after the other. Long threads grow to hundreds of MB, and each turn
/// says again who reviews, so the end is enough; a turn longer than the last
/// step leaves it unknown until the next one.
const TAIL_STEPS: [u64; 3] = [1 << 20, 8 << 20, 64 << 20];

/// Who reviews a Codex thread's approval requests, as the newest turn in its
/// transcript from byte `offset` on says, and the offset to carry on from.
/// 0 = not read before: only the end is searched. `None` = no turn has started
/// since `offset`, so that what was read before still holds.
pub fn codex_reviewer(path: &Path, offset: u64) -> (Option<Reviewer>, u64) {
	// what cannot be read may hold a new turn: searched from the end next time
	let unread = (Some(Reviewer::Unknown), 0);
	if !is_transcript(path, &paths::codex_home()) {
		return unread;
	}
	reviewer_from(path, offset, &TAIL_STEPS).unwrap_or(unread)
}

fn reviewer_from(path: &Path, offset: u64, steps: &[u64]) -> std::io::Result<(Option<Reviewer>, u64)> {
	let file = std::fs::File::open(path)?;
	let len = file.metadata()?.len();
	if offset > 0 && offset <= len {
		let mut found = None;
		let end = each_line(&file, offset, |line| found = turn_reviewer(line).or(found.take()))?;
		return Ok((found, end));
	}
	let mut end = 0;
	for step in steps {
		// from inside a line, most likely: what is left of that one is skipped
		let from = len.saturating_sub(*step).saturating_sub(1);
		let (mut found, mut whole) = (None, from == 0);
		end = each_line(&file, from, |line| {
			if whole {
				found = turn_reviewer(line).or(found.take());
			}
			whole = true;
		})?;
		if found.is_some() {
			return Ok((found, end));
		}
		if from == 0 {
			break;
		}
	}
	Ok((Some(Reviewer::Unknown), end))
}

/// If a line of a Codex transcript starts a turn: who reviews its approval
/// requests.
fn turn_reviewer(line: &[u8]) -> Option<Reviewer> {
	// the type comes first; most lines are long and of other types
	let start = &line[..line.len().min(256)];
	if !start.windows(14).any(|w| w == b"\"turn_context\"") {
		return None;
	}
	let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else { return Some(Reviewer::Unknown) };
	if value.get("type").and_then(|t| t.as_str()) != Some("turn_context") {
		return None;
	}
	let field = |name: &str| value.get("payload").and_then(|p| p.get(name)).and_then(|v| v.as_str());
	let auto = match field("approvals_reviewer") {
		Some(name) if is_auto_reviewer(name) => true,
		Some("user") => false,
		_ => return Some(Reviewer::Unknown),
	};
	let Some(turn) = field("turn_id") else { return Some(Reviewer::Unknown) };
	Some(Reviewer::Of(TurnReviewer { turn: turn.to_owned(), auto }))
}

/// Whether a value of Codex's `approvals_reviewer` is the automatic reviewer
/// ("guardian_subagent" is its old name).
fn is_auto_reviewer(value: &str) -> bool {
	matches!(value, "auto_review" | "guardian_subagent")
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
/// reviewer: top-level `approvals_reviewer` (`is_auto_reviewer`). The desktop
/// app can also set this per thread (`codex_reviewer`).
fn auto_review_in(config: &str) -> bool {
	for line in config.lines().map(str::trim) {
		if line.starts_with('[') {
			break; // top-level keys end at the first table
		}
		if let Some((name, value)) = line.split_once('=')
			&& name.trim() == "approvals_reviewer"
		{
			let value = value.split('#').next().unwrap_or("").trim().trim_matches(['"', '\'']);
			return is_auto_reviewer(value);
		}
	}
	false
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_title_far_from_the_end_of_the_transcript_is_found() {
		let dir = crate::paths::test_folder("title");
		let path = dir.join("transcript.jsonl");
		let filler = format!("{{\"type\":\"user\",\"text\":\"{}\"}}\n", "x".repeat(64 * 1024));
		let mut text = String::from("{\"type\":\"custom-title\",\"customTitle\":\"First\",\"sessionId\":\"s\"}\n");
		for _ in 0..40 {
			text.push_str(&filler); // well over 1 MiB after the title
		}
		std::fs::write(&path, &text).unwrap();

		let title_from = |path: &Path, offset| {
			let read = claude_from(path, "s", offset);
			(read.title, read.read_to)
		};
		let (title, offset) = title_from(&path, 0);
		assert_eq!(title.as_deref(), Some("First"));
		assert_eq!(offset, text.len() as u64);

		// later calls read only what was added; a half-written line waits
		let more = "{\"type\":\"custom-title\",\"customTitle\":\"Second\"}\n{\"type\":\"custom-title\",\"customTitle\":\"Half";
		std::fs::write(&path, format!("{text}{more}")).unwrap();
		let (title, next) = title_from(&path, offset);
		assert_eq!(title.as_deref(), Some("Second"));
		assert_eq!(next, offset + more.find('\n').unwrap() as u64 + 1);
		assert_eq!(title_from(&path, next), (None, next));

		// a file replaced by a shorter one is read again from the start
		std::fs::write(&path, "{\"type\":\"custom-title\",\"customTitle\":\"Third\"}\n").unwrap();
		assert_eq!(title_from(&path, next).0.as_deref(), Some("Third"));
		std::fs::remove_dir_all(&dir).unwrap();
		assert_eq!(title_from(&path, 7), (None, 7));
	}

	/// A line of a Codex transcript that starts turn `id`.
	fn turn(id: &str, reviewer: &str) -> String {
		format!(
			"{{\"timestamp\":\"t\",\"ordinal\":1,\"type\":\"turn_context\",\"payload\":{{\"turn_id\":\"{id}\",\"approvals_reviewer\":{reviewer}}}}}\n"
		)
	}

	fn of(turn: &str, auto: bool) -> Option<Reviewer> {
		Some(Reviewer::Of(TurnReviewer { turn: turn.to_owned(), auto }))
	}

	/// One that only talks about it.
	const OTHER: &str = "{\"type\":\"response_item\",\"payload\":{\"text\":\"turn_context\",\"approvals_reviewer\":\"user\"}}\n";

	fn read(path: &Path, offset: u64, steps: &[u64]) -> (Option<Reviewer>, u64) {
		reviewer_from(path, offset, steps).unwrap()
	}

	#[test]
	fn a_transcript_says_which_session_started_it() {
		let from = |entries: &str| format!("{{\"type\":\"derived-from\",\"v\":1,\"sessionId\":\"s\",\"sessions\":[{entries}]}}");
		let entry = |id: &str, via: &str| format!("{{\"type\":\"claude_code_session\",\"id\":\"{id}\",\"via\":\"{via}\"}}");
		let launch = |id: &str, started: &str| {
			format!("{{\"type\":\"claude_code_session\",\"id\":\"{id}\",\"via\":\"launch\",\"started\":\"{started}\"}}")
		};
		let parent = |line: &str| started_by(line.as_bytes(), "s");
		assert_eq!(parent(&from(&launch("p", "s"))).as_deref(), Some("p"));
		// said again after compacting
		assert_eq!(parent(&from(&[launch("p", "s"), entry("s", "compact")].join(","))).as_deref(), Some("p"));
		// a fork also has who started the session it comes from
		assert_eq!(parent(&from(&[launch("q", "other"), entry("other", "fork"), launch("p", "s")].join(","))).as_deref(), Some("p"));
		assert_eq!(parent(&from(&[launch("q", "other"), entry("other", "fork")].join(","))), None);
		// resumed or compacted only: nobody started it
		assert_eq!(parent(&from(&entry("s", "resume"))), None);
		assert_eq!(parent(&from(&launch("s", "s"))), None);
		assert_eq!(parent("{\"type\":\"user\",\"text\":\"\\\"derived-from\\\"\"}"), None);

		// read along with the title, and only from what was added
		let dir = crate::paths::test_folder("parent");
		let path = dir.join("transcript.jsonl");
		let text = format!("{}\n{{\"type\":\"custom-title\",\"customTitle\":\"Child\"}}\n", from(&launch("p", "s")));
		std::fs::write(&path, &text).unwrap();
		let end = text.len() as u64;
		let read = |title: Option<&str>, parent: Option<&str>| ClaudeRead {
			title: title.map(str::to_owned),
			parent: parent.map(str::to_owned),
			read_to: end,
		};
		assert_eq!(claude_from(&path, "s", 0), read(Some("Child"), Some("p")));
		assert_eq!(claude_from(&path, "s", end), read(None, None));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn the_newest_turn_says_who_reviews_a_codex_threads_requests() {
		let dir = crate::paths::test_folder("reviewer");
		let path = dir.join("rollout.jsonl");
		let auto = turn("t2", "\"auto_review\"");
		let text = [&turn("t1", "\"user\""), OTHER, &auto, OTHER, OTHER].concat();
		std::fs::write(&path, &text).unwrap();
		let end = text.len() as u64;
		assert_eq!(read(&path, 0, &TAIL_STEPS), (of("t2", true), end));

		// the end is searched further back only until a turn is found
		let from_last = (auto.len() + 2 * OTHER.len()) as u64;
		assert_eq!(read(&path, 0, &[10, from_last - 1]), (Some(Reviewer::Unknown), end));
		assert_eq!(read(&path, 0, &[10, from_last]), (of("t2", true), end));

		// later calls read only what was added; a half-written line waits
		assert_eq!(read(&path, end, &TAIL_STEPS), (None, end));
		let more = turn("t3", "\"user\"");
		std::fs::write(&path, format!("{text}{more}{}", auto.trim_end())).unwrap();
		assert_eq!(read(&path, end, &TAIL_STEPS), (of("t3", false), end + more.len() as u64));

		// a file replaced by a shorter one is searched again
		std::fs::write(&path, turn("t4", "\"guardian_subagent\"")).unwrap();
		assert_eq!(read(&path, end, &TAIL_STEPS).0, of("t4", true));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_newer_turn_that_does_not_say_who_reviews_leaves_it_unknown() {
		let dir = crate::paths::test_folder("reviewer-unknown");
		let path = dir.join("rollout.jsonl");
		let auto = turn("t1", "\"auto_review\"");
		let end = auto.len() as u64;
		let no_field = "{\"type\":\"turn_context\",\"payload\":{\"turn_id\":\"t2\"}}\n".to_owned();
		let no_turn = "{\"type\":\"turn_context\",\"payload\":{\"approvals_reviewer\":\"auto_review\"}}\n".to_owned();
		let broken = "{\"type\":\"turn_context\",\"payload\":{\n".to_owned();
		for newer in [turn("t2", "\"someone_new\""), turn("t2", "null"), no_field, no_turn, broken] {
			std::fs::write(&path, format!("{auto}{newer}")).unwrap();
			assert_eq!(read(&path, 0, &TAIL_STEPS).0, Some(Reviewer::Unknown), "{newer}");
			assert_eq!(read(&path, end, &TAIL_STEPS).0, Some(Reviewer::Unknown), "{newer}");
		}
		// no turn at all
		std::fs::write(&path, OTHER).unwrap();
		assert_eq!(read(&path, 0, &TAIL_STEPS).0, Some(Reviewer::Unknown));
		std::fs::remove_dir_all(&dir).unwrap();
		// and a transcript that is not there
		let gone = paths::codex_home().join("sessions").join("agentj-test-not-there.jsonl");
		assert_eq!(codex_reviewer(&gone, end), (Some(Reviewer::Unknown), 0));
	}

	#[test]
	fn only_a_transcript_in_the_agents_own_folder_is_opened() {
		// by the path alone: nothing here is opened, or even there
		let home = Path::new(r"C:\Users\me\.codex");
		for path in [
			r"C:\Users\me\.codex\sessions\2030\a.jsonl",
			r"\\?\C:\Users\me\.codex\sessions\a.jsonl",
			r"c:/users/ME/.codex/sessions/a.JSONL",
		] {
			assert!(is_transcript(Path::new(path), home), "{path}");
		}
		for path in [
			r"\\server\share\a.jsonl",
			r"\\server\share\Users\me\.codex\sessions\a.jsonl",
			r"\\?\UNC\server\share\a.jsonl",
			r"//server/share/a.jsonl",
			r"\\.\pipe\a.jsonl",
			r"\\?\GLOBALROOT\Device\Mup\server\share\a.jsonl",
			r"\\.\C:\Users\me\.codex\a.jsonl",
			r"C:\Users\me\.codex\..\a.jsonl",
			r"\\?\C:\Users\me\.codex\..\a.jsonl",
			r"\\?\C:\Users\me\.codex\x/../../a.jsonl",
			r"C:\Users\me\.codex-other\a.jsonl",
			r"D:\Users\me\.codex\a.jsonl",
			r"C:Users\me\.codex\a.jsonl",
			r"\Users\me\.codex\a.jsonl",
			r"sessions\a.jsonl",
			r"C:\Users\me\.codex\a.jsonl:stream.jsonl",
			r"C:\Users\me\.codex\auth.json",
			r"C:\Users\me\.codex",
			"",
		] {
			assert!(!is_transcript(Path::new(path), home), "{path}");
			assert_eq!(codex_reviewer(Path::new(path), 7), (Some(Reviewer::Unknown), 0), "{path}");
			assert_eq!(claude_transcript(Path::new(path), "s", 7), ClaudeRead { title: None, parent: None, read_to: 7 }, "{path}");
		}
		// a folder the user has put on a share is theirs to read
		let share = Path::new(r"\\nas\home\codex");
		assert!(is_transcript(Path::new(r"\\?\UNC\NAS\home\codex\sessions\a.jsonl"), share));
		assert!(!is_transcript(Path::new(r"\\nas\other\codex\sessions\a.jsonl"), share));
		// and with no folder to go by, nothing is opened
		assert!(!is_transcript(Path::new(r"C:\a.jsonl"), Path::new("")));
		assert!(!is_transcript(Path::new(r"C:\a.jsonl"), Path::new(r"C:\")));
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
