//! A hook event as the plugin receives it (see `agentj::protocol`), and what
//! it says a session is doing.

use serde::Deserialize;

use super::model::State;

/// The hook events AgentJ acts on, named as the agents name them. `hooks`
/// installs exactly these (each for the agents that have it); any other
/// event is `Other`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum Hook {
	SessionStart,
	UserPromptSubmit,
	PreToolUse,
	PostToolUse,
	PostToolUseFailure,
	PostToolBatch,
	PermissionRequest,
	Notification,
	Stop,
	StopFailure,
	/// Codex only.
	Interrupt,
	SessionEnd,
	#[default]
	Other,
}

impl Hook {
	pub const ALL: [Hook; 12] = [
		Hook::SessionStart,
		Hook::UserPromptSubmit,
		Hook::PreToolUse,
		Hook::PostToolUse,
		Hook::PostToolUseFailure,
		Hook::PostToolBatch,
		Hook::PermissionRequest,
		Hook::Notification,
		Hook::Stop,
		Hook::StopFailure,
		Hook::Interrupt,
		Hook::SessionEnd,
	];

	pub fn name(self) -> &'static str {
		match self {
			Hook::SessionStart => "SessionStart",
			Hook::UserPromptSubmit => "UserPromptSubmit",
			Hook::PreToolUse => "PreToolUse",
			Hook::PostToolUse => "PostToolUse",
			Hook::PostToolUseFailure => "PostToolUseFailure",
			Hook::PostToolBatch => "PostToolBatch",
			Hook::PermissionRequest => "PermissionRequest",
			Hook::Notification => "Notification",
			Hook::Stop => "Stop",
			Hook::StopFailure => "StopFailure",
			Hook::Interrupt => "Interrupt",
			Hook::SessionEnd => "SessionEnd",
			Hook::Other => "(other)",
		}
	}

	/// A turn or a batch of tool calls is over: approval requests from before
	/// it are settled.
	pub fn settles(self) -> bool {
		matches!(self, Hook::Stop | Hook::StopFailure | Hook::Interrupt | Hook::SessionStart | Hook::UserPromptSubmit | Hook::PostToolBatch)
	}
}

impl From<String> for Hook {
	fn from(name: String) -> Self {
		Hook::ALL.into_iter().find(|h| h.name() == name).unwrap_or(Hook::Other)
	}
}

#[derive(Default, Deserialize)]
pub struct Event {
	#[serde(rename = "hook_event_name")]
	pub hook: Hook,
	pub session_id: String,
	pub cwd: Option<String>,
	pub transcript_path: Option<String>,
	pub notification_type: Option<String>,
	pub session_title: Option<String>,
	pub agent_id: Option<String>,
	pub agent_type: Option<String>,
	pub tool_use_id: Option<String>,
	/// None from hook commands installed before this was passed on.
	pub tool_name: Option<String>,
	/// Codex: the turn it is of. None from hook commands installed before.
	pub turn_id: Option<String>,
	/// Claude Code: the prompt it is about. None from older versions of it,
	/// and from hook commands installed before.
	pub prompt_id: Option<String>,
	/// SessionStart: why the session started (startup, resume, compact...).
	pub source: Option<String>,
	/// Hash of the tool call's input, added by agentj-hook.
	pub call: Option<u64>,
	/// Claude Code's Stop: the background tasks still in flight (type and
	/// status only). None from Codex and older Claude Code.
	pub background_tasks: Option<Vec<BackgroundTask>>,
	/// When the hook ran (ms since epoch); 0 from a hook command that did not
	/// say, taken as the time it arrived.
	#[serde(default)]
	pub ts: u64,
}

#[derive(Default, Deserialize)]
pub struct BackgroundTask {
	#[serde(default, rename = "type")]
	pub kind: String,
	#[serde(default)]
	pub status: String,
}

impl Event {
	/// A turn ended with background work still to wake the session up.
	/// Every task listed counts, whatever its status: Claude Code lists only
	/// work in flight, and one that has just finished still wakes it to report.
	pub fn waits_on_background(&self) -> bool {
		self.background_tasks.as_ref().is_some_and(|tasks| !tasks.is_empty())
	}

	/// Codex: whether this approval request goes to whoever reviews the
	/// thread's. The config file can name another reviewer for the tools of an
	/// app, and nothing in the hook tells those from other tools, so only
	/// commands and file edits are sure.
	pub fn goes_to_threads_reviewer(&self) -> bool {
		matches!(self.tool_name.as_deref(), Some("Bash" | "apply_patch"))
	}

	/// Claude Code's reminder, about 6 s into an unanswered approval prompt.
	pub fn is_permission_reminder(&self) -> bool {
		self.hook == Hook::Notification && self.notification_type.as_deref() == Some("permission_prompt")
	}
}

/// What an event says the session is doing, apart from approvals.
pub fn next_state(event: &Event) -> Option<State> {
	match event.hook {
		Hook::SessionStart | Hook::Interrupt => Some(State::Idle),
		// A request says so too: the events before it may have been missed.
		Hook::UserPromptSubmit
		| Hook::PreToolUse
		| Hook::PermissionRequest
		| Hook::PostToolUse
		| Hook::PostToolUseFailure
		| Hook::PostToolBatch => Some(State::Working),
		// agent_needs_input is left out: it also carries auto-mode classifier
		// notices that need nobody.
		Hook::Notification => match event.notification_type.as_deref() {
			Some("elicitation_dialog" | "elicitation_url_dialog") => Some(State::Input),
			Some("idle_prompt") => Some(State::Done),
			_ => None,
		},
		Hook::Stop if event.waits_on_background() => Some(State::Background),
		Hook::Stop => Some(State::Done),
		Hook::StopFailure => Some(State::Error),
		Hook::SessionEnd | Hook::Other => None,
	}
}

/// Whether the event comes from a turn, which a prompt has begun: a session
/// started but never used has none.
pub fn in_turn(event: &Event) -> bool {
	match event.hook {
		// "idle_prompt" also comes with nothing asked yet
		Hook::Notification => next_state(event) == Some(State::Input) || event.is_permission_reminder(),
		Hook::SessionStart | Hook::Interrupt => false,
		_ => next_state(event).is_some(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hook_names_read_back_and_unknown_ones_are_other() {
		for hook in Hook::ALL {
			assert_eq!(Hook::from(hook.name().to_owned()), hook);
		}
		assert_eq!(Hook::from("SubagentStart".to_owned()), Hook::Other);
		let event: Event = serde_json::from_str(r#"{"hook_event_name":"PreCompact","session_id":"s"}"#).unwrap();
		assert_eq!((event.hook, next_state(&event)), (Hook::Other, None));
	}

	#[test]
	fn an_event_without_its_name_or_session_is_not_read() {
		assert!(serde_json::from_str::<Event>(r#"{"session_id":"s"}"#).is_err());
		assert!(serde_json::from_str::<Event>(r#"{"hook_event_name":"Stop"}"#).is_err());
	}
}
