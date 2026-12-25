//! What the agents' own files say: session names (Claude Code's transcript
//! title, Codex's thread names), which session started a Claude Code one, and
//! whether Codex sends approval requests to its automatic reviewer (the config
//! file, and each thread's transcript).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Component, Path, Prefix};

use crate::paths;
use crate::win::file::open_here;

/// What a part of a Claude Code transcript says.
#[derive(Debug, PartialEq)]
pub struct ClaudeRead {
	/// The newest `customTitle`.
	pub title: Option<String>,
	/// The id of the session that started this one.
	pub parent: Option<String>,
	/// Where to carry on next time: after the last complete line.
	pub read_to: u64,
	/// It was read from its start, not just what was added: no `parent` then
	/// means that the transcript names none, or none that can be read.
	pub whole: bool,
}

/// Whether `path` is that of a transcript in `folder`, by the paths alone.
fn is_transcript_in(path: &Path, folder: &Path) -> bool {
	let (Some(path_parts), Some(folder_parts)) = (parts(path), parts(folder)) else { return false };
	let inside = folder_parts.len() > 2 && path_parts.len() > folder_parts.len() && path_parts.starts_with(&folder_parts);
	inside && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
}

/// The parts of a full path on a drive, as Windows compares them: `C:\x` and
/// `\\?\C:\X` (as Codex writes it) are the same. None for a path that is not
/// full, goes up (`..`), or names a network share, a device or a data stream.
fn parts(path: &Path) -> Option<Vec<String>> {
	let mut parts = Vec::new();
	for part in path.components() {
		parts.push(match part {
			Component::Prefix(p) => match p.kind() {
				Prefix::Disk(d) | Prefix::VerbatimDisk(d) => char::from(d).to_lowercase().to_string(),
				_ => return None,
			},
			Component::RootDir => String::new(),
			Component::Normal(name) => name.to_str().filter(|n| !n.contains([':', '/']) && *n != "..")?.to_lowercase(),
			Component::CurDir | Component::ParentDir => return None,
		});
	}
	// a drive, and its root
	(parts.len() >= 2 && !parts[0].is_empty() && parts[1].is_empty()).then_some(parts)
}

/// Read the transcript of Claude Code session `id` from byte `offset` on. The
/// title can be anywhere in the file, so the first call reads all of it and
/// later calls only what was added.
pub fn claude_transcript(path: &Path, id: &str, mut offset: u64) -> ClaudeRead {
	let Ok(file) = std::fs::File::open(path) else { return ClaudeRead { title: None, parent: None, read_to: offset, whole: false } };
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
	// nothing complete in it yet says nothing
	let whole = offset == 0 && read_to.as_ref().is_ok_and(|to| *to > 0);
	ClaudeRead { title, parent, read_to: read_to.unwrap_or(offset), whole }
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

/// Whether the user sent the prompt `prompt` of a Claude Code session, as its
/// transcript says: Claude Code also starts turns itself, as for a message of
/// another session or when background work is done. `None` = it does not say,
/// or not yet: the line is written just after the hook. This is Claude Code's
/// own format, which may change: then it is just not known.
pub fn claude_prompt(path: &Path, prompt: &str) -> Option<bool> {
	let file = std::fs::File::open(path).ok()?;
	let from = file.metadata().ok()?.len().saturating_sub(PROMPT_TAIL);
	let mut by_user = None;
	each_line(&file, from, |line| {
		// several lines can be of one prompt: what the user sent counts
		if by_user != Some(true) {
			by_user = sent_by_user(line, prompt).or(by_user);
		}
	})
	.ok()?;
	by_user
}

/// How much of the end of a transcript is searched for a prompt just sent.
const PROMPT_TAIL: u64 = 4 << 20;

/// What a line of a Claude Code transcript says of who sent `prompt`.
fn sent_by_user(line: &[u8], prompt: &str) -> Option<bool> {
	if prompt.is_empty() || !line.windows(prompt.len()).any(|w| w == prompt.as_bytes()) {
		return None;
	}
	let value = serde_json::from_slice::<serde_json::Value>(line).ok()?;
	let text = |key: &str| value.get(key).and_then(|v| v.as_str());
	if text("type") != Some("user") || text("promptId") != Some(prompt) {
		return None;
	}
	match value.get("origin").and_then(|o| o.get("kind")).and_then(|k| k.as_str()) {
		Some(kind) => Some(kind == "human"),
		None => (value.get("hostSaysNotTyped").and_then(|v| v.as_bool()) == Some(true)).then_some(false),
	}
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

/// How much of the end of a Codex transcript is searched for a turn, one step
/// after the other. Long threads grow to hundreds of MB, and a turn at work
/// began near the end; one that began before the last step is not found.
const TAIL_STEPS: [u64; 3] = [1 << 20, 8 << 20, 64 << 20];

/// Who reviews the approval requests of the turn `turn` of a Codex thread, as
/// its transcript says: the automatic reviewer (`true`) or the user. `None` =
/// it does not say, or is not to be read; an error = it could not be read.
///
/// `path` comes from a hook event, and anything that can reach the listener
/// can name one; opening a network share, or a device, connects to it. So only
/// a transcript in the folder Codex keeps them in is opened, and only on this
/// computer, with no link followed (`open_here`): nothing goes over the
/// network for what is no more than a better guess.
pub fn codex_reviewer(path: &Path, turn: &str) -> std::io::Result<Option<bool>> {
	reviewer_in(&paths::codex_home().join("sessions"), path, turn)
}

fn reviewer_in(folder: &Path, path: &Path, turn: &str) -> std::io::Result<Option<bool>> {
	if !is_transcript_in(path, folder) {
		return Ok(None);
	}
	match open_here(path)? {
		Some(file) => reviewer_from(&file, turn, &TAIL_STEPS),
		None => Ok(None),
	}
}

fn reviewer_from(file: &std::fs::File, turn: &str, steps: &[u64]) -> std::io::Result<Option<bool>> {
	let len = file.metadata()?.len();
	for step in steps {
		// from inside a line, most likely: what is left of that one is skipped
		let from = len.saturating_sub(*step).saturating_sub(1);
		let (mut found, mut whole) = (None, from == 0);
		each_line(file, from, |line| {
			if whole {
				found = turn_reviewer(line, turn).or(found);
			}
			whole = true;
		})?;
		if let Some(reviewer) = found {
			return Ok(reviewer);
		}
		if from == 0 {
			break;
		}
	}
	Ok(None)
}

/// If a line of a Codex transcript is about the turn `turn`, or may be, who it
/// says reviews that turn's approval requests: `Some(None)` = it does not say.
/// Codex writes such a line at the start of a turn, sometimes again later on.
fn turn_reviewer(line: &[u8], turn: &str) -> Option<Option<bool>> {
	// the type comes first; most lines are long and of other types
	let start = &line[..line.len().min(256)];
	if !start.windows(14).any(|w| w == b"\"turn_context\"") {
		return None;
	}
	let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else { return Some(None) };
	if value.get("type").and_then(|t| t.as_str()) != Some("turn_context") {
		return None;
	}
	let field = |name: &str| value.get("payload").and_then(|p| p.get(name)).and_then(|v| v.as_str());
	match field("turn_id") {
		Some(id) if id != turn => return None,
		Some(_) => {}
		None => return Some(None),
	}
	Some(match field("approvals_reviewer") {
		Some(name) if is_auto_reviewer(name) => Some(true),
		Some("user") => Some(false),
		_ => None,
	})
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

		let claude_title = |path: &Path, offset| {
			let read = claude_transcript(path, "s", offset);
			(read.title, read.read_to)
		};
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
		std::fs::remove_dir_all(&dir).unwrap();
		assert_eq!(claude_title(&path, 7), (None, 7));
	}

	/// A line of a Codex transcript that starts turn `id`.
	fn turn(id: &str, reviewer: &str) -> String {
		format!(
			"{{\"timestamp\":\"t\",\"ordinal\":1,\"type\":\"turn_context\",\"payload\":{{\"turn_id\":\"{id}\",\"approvals_reviewer\":{reviewer}}}}}\n"
		)
	}

	/// One that only talks about it.
	const OTHER: &str = "{\"type\":\"response_item\",\"payload\":{\"text\":\"turn_context\",\"approvals_reviewer\":\"user\"}}\n";

	fn read(path: &Path, turn: &str, steps: &[u64]) -> Option<bool> {
		reviewer_from(&std::fs::File::open(path).unwrap(), turn, steps).unwrap()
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
		let read = |title: Option<&str>, parent: Option<&str>, whole| ClaudeRead {
			title: title.map(str::to_owned),
			parent: parent.map(str::to_owned),
			read_to: end,
			whole,
		};
		assert_eq!(claude_transcript(&path, "s", 0), read(Some("Child"), Some("p"), true));
		assert_eq!(claude_transcript(&path, "s", end), read(None, None, false));
		// a shorter file in its place is read from its start
		std::fs::write(&path, "{}\n").unwrap();
		assert_eq!(claude_transcript(&path, "s", end), ClaudeRead { title: None, parent: None, read_to: 3, whole: true });
		// not read, or no complete line in it yet: that says nothing
		std::fs::write(&path, "{\"type\":").unwrap();
		assert!(!claude_transcript(&path, "s", 0).whole);
		assert!(!claude_transcript(&dir.join("none.jsonl"), "s", 0).whole);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_codex_transcript_says_who_reviews_the_requests_of_a_turn() {
		let dir = crate::paths::test_folder("reviewer");
		let path = dir.join("rollout.jsonl");
		let auto = turn("t2", "\"auto_review\"");
		let text = [&turn("t1", "\"user\""), OTHER, &auto, OTHER, OTHER].concat();
		std::fs::write(&path, &text).unwrap();
		assert_eq!(read(&path, "t1", &TAIL_STEPS), Some(false));
		assert_eq!(read(&path, "t2", &TAIL_STEPS), Some(true));
		// what it says of other turns says nothing of this one
		assert_eq!(read(&path, "t3", &TAIL_STEPS), None);

		// the end is searched further back only until the turn is found
		let from_last = (auto.len() + 2 * OTHER.len()) as u64;
		assert_eq!(read(&path, "t2", &[10, from_last - 1]), None);
		assert_eq!(read(&path, "t2", &[10, from_last]), Some(true));
		assert_eq!(read(&path, "t1", &[10, from_last]), None);

		// a half-written line waits; the old name of the reviewer will do
		let more = turn("t3", "\"guardian_subagent\"");
		std::fs::write(&path, format!("{text}{}", more.trim_end())).unwrap();
		assert_eq!(read(&path, "t3", &TAIL_STEPS), None);
		std::fs::write(&path, format!("{text}{more}")).unwrap();
		assert_eq!(read(&path, "t3", &TAIL_STEPS), Some(true));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn a_later_line_that_does_not_say_who_reviews_a_turn_leaves_it_unknown() {
		let dir = crate::paths::test_folder("reviewer-unknown");
		let path = dir.join("rollout.jsonl");
		let auto = turn("t1", "\"auto_review\"");
		let no_field = "{\"type\":\"turn_context\",\"payload\":{\"turn_id\":\"t1\"}}\n".to_owned();
		let no_turn = "{\"type\":\"turn_context\",\"payload\":{\"approvals_reviewer\":\"auto_review\"}}\n".to_owned();
		let broken = "{\"type\":\"turn_context\",\"payload\":{\n".to_owned();
		for later in [turn("t1", "\"someone_new\""), turn("t1", "null"), no_field, no_turn, broken] {
			std::fs::write(&path, format!("{auto}{later}")).unwrap();
			assert_eq!(read(&path, "t1", &TAIL_STEPS), None, "{later}");
			// said again after that, it is known
			std::fs::write(&path, format!("{later}{auto}")).unwrap();
			assert_eq!(read(&path, "t1", &TAIL_STEPS), Some(true), "{later}");
		}
		// a transcript that is not there is not one that does not say
		assert!(reviewer_in(&dir, &dir.join("not-there.jsonl"), "t1").is_err());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn only_a_transcript_in_codexs_own_folder_is_opened() {
		// by the path alone: nothing here is opened, or even there
		let folder = Path::new(r"C:\Users\me\.codex\sessions");
		for path in [
			r"C:\Users\me\.codex\sessions\2030\a.jsonl",
			r"\\?\C:\Users\me\.codex\sessions\a.jsonl",
			r"c:/users/ME/.codex/sessions/a.JSONL",
		] {
			assert!(is_transcript_in(Path::new(path), folder), "{path}");
		}
		for path in [
			r"\\server\share\a.jsonl",
			r"\\server\share\Users\me\.codex\sessions\a.jsonl",
			r"\\?\UNC\server\share\a.jsonl",
			r"//server/share/a.jsonl",
			r"\\.\pipe\a.jsonl",
			r"\\?\GLOBALROOT\Device\Mup\server\share\a.jsonl",
			r"\\.\C:\Users\me\.codex\sessions\a.jsonl",
			r"C:\Users\me\.codex\sessions\..\a.jsonl",
			r"\\?\C:\Users\me\.codex\sessions\..\a.jsonl",
			r"\\?\C:\Users\me\.codex\sessions\x/../../a.jsonl",
			r"C:\Users\me\.codex\sessions-other\a.jsonl",
			r"D:\Users\me\.codex\sessions\a.jsonl",
			r"C:Users\me\.codex\sessions\a.jsonl",
			r"\Users\me\.codex\sessions\a.jsonl",
			r"sessions\a.jsonl",
			r"C:\Users\me\.codex\sessions\a.jsonl:stream.jsonl",
			r"C:\Users\me\.codex\sessions\auth.json",
			r"C:\Users\me\.codex\sessions",
			// next to it are files of repositories, links and all
			r"C:\Users\me\.codex\worktrees\1\repo\a.jsonl",
			r"C:\Users\me\.codex\a.jsonl",
			"",
		] {
			assert!(!is_transcript_in(Path::new(path), folder), "{path}");
			assert_eq!(codex_reviewer(Path::new(path), "t1").unwrap(), None, "{path}");
		}
		// not even when the folder is on a share, and with no folder to go by
		for folder in [r"\\nas\home\codex\sessions", "", "sessions", r"C:\"] {
			let path = Path::new(folder).join("a.jsonl");
			assert!(!is_transcript_in(&path, Path::new(folder)), "{folder}");
			assert_eq!(reviewer_in(Path::new(folder), &path, "t1").unwrap(), None, "{folder}");
		}
	}

	/// Make `link` a junction to `folder`, which needs no rights.
	fn junction(folder: &Path, link: &Path) {
		let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(folder).output().unwrap();
		assert!(made.status.success(), "{made:?}");
	}

	#[test]
	fn a_transcript_is_not_opened_through_a_link() {
		let dir = paths::test_folder("links");
		let (folder, outside) = (dir.join("sessions"), dir.join("outside"));
		for made in [folder.join("2030"), outside.join("2030")] {
			std::fs::create_dir_all(&made).unwrap();
			std::fs::write(made.join("a.jsonl"), turn("t1", "\"auto_review\"")).unwrap();
		}
		let read = |folder: &Path, path: &str| reviewer_in(folder, &folder.join(path), "t1").unwrap();
		assert_eq!(read(&folder, r"2030\a.jsonl"), Some(true));
		assert_eq!(read(&folder, r"2030\A.JSONL"), Some(true));

		// a folder on the way, next to the file or further up
		junction(&outside, &folder.join("linked"));
		junction(&outside.join("2030"), &folder.join(r"2030\linked"));
		for path in [r"linked\2030\a.jsonl", r"2030\linked\a.jsonl", r"linked\not\there.jsonl"] {
			assert_eq!(read(&folder, path), None, "{path}");
		}
		// the file itself
		let link = folder.join(r"2030\link.jsonl");
		if paths::link_made(&outside.join(r"2030\a.jsonl"), &link) {
			assert_eq!(read(&folder, r"2030\link.jsonl"), None);
		}
		// the whole folder, or one further up: it may be on a share
		let moved = dir.join("moved");
		junction(&folder, &moved);
		assert_eq!(read(&moved, r"2030\a.jsonl"), None);
		junction(&dir, &outside.join("up"));
		assert_eq!(read(&outside.join(r"up\sessions"), r"2030\a.jsonl"), None);
		std::fs::remove_dir_all(&dir).unwrap();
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

	#[test]
	fn the_transcript_says_who_sent_a_prompt() {
		let line = |id: &str, more: &str| format!("{{\"type\":\"user\",\"message\":{{\"content\":\"x\"}},\"promptId\":\"{id}\"{more}}}\n");
		let human = ",\"origin\":{\"kind\":\"human\"},\"promptSource\":\"sdk\"";
		let peer = ",\"isMeta\":true,\"origin\":{\"kind\":\"peer\",\"from\":\"y\"}";
		let host = ",\"promptSource\":\"sdk\",\"hostSaysNotTyped\":true";
		let file = std::env::temp_dir().join(format!("agentj-prompt-{}.jsonl", std::process::id()));
		let read = |text: &str| {
			std::fs::write(&file, text).unwrap();
			claude_prompt(&file, "p1")
		};
		assert_eq!(read(&line("p1", human)), Some(true));
		assert_eq!(read(&line("p1", peer)), Some(false));
		assert_eq!(read(&line("p1", host)), Some(false));
		// no mark, or one only read as text
		assert_eq!(read(&line("p1", "")), None);
		assert_eq!(read(&line("p1", ",\"isMeta\":true")), None);
		assert_eq!(read(&line("p1", ",\"origin\":\"human\"")), None);
		// others, another type of line, and one still being written
		assert_eq!(read(&(line("p2", human) + "{\"type\":\"assistant\",\"promptId\":\"p1\",\"origin\":{\"kind\":\"human\"}}\n")), None);
		assert_eq!(read(line("p1", human).trim_end()), None);
		assert_eq!(read(&line("p2", &format!("{human},\"after\":\"p1\""))), None);
		// what the user sent counts, wherever it comes among the lines
		for (a, b) in [(human, peer), (peer, human)] {
			assert_eq!(read(&(line("p1", a) + "not json p1\n" + &line("p1", b) + &line("p1", ""))), Some(true));
		}
		std::fs::remove_file(&file).unwrap();
		assert_eq!(claude_prompt(&file, "p1"), None);
	}
}
