//! What agentj.exe (the plugin) and agentj-hook.exe (the hook command) share:
//! how a hook event gets from one to the other (`protocol`). Everything else
//! lives in the plugin's own modules (see main.rs).

pub mod protocol;
