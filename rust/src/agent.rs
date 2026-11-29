//! The coding agents tayson can run, and what differs between them: where an
//! account keeps its data, how a session is resumed, and which features work.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Pi,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Pi];

    /// The command name, also used in `--agent` and pane titles.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Pi => "pi",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Pi => "Pi",
        }
    }

    pub fn parse(text: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|a| a.id().eq_ignore_ascii_case(text.trim()))
    }

    /// The variable that moves the agent's data (login, sessions, settings),
    /// which is how accounts are kept apart.
    pub fn home_env(self) -> &'static str {
        match self {
            Agent::Claude => "CLAUDE_CONFIG_DIR",
            Agent::Codex => "CODEX_HOME",
            Agent::Pi => "PI_CODING_AGENT_DIR",
        }
    }

    /// Copying a session to another account is only known to work for Claude.
    pub fn can_hand_off(self) -> bool {
        self == Agent::Claude
    }

    /// Whether tayson can read how much of the usage limit is spent.
    pub fn reports_usage(self) -> bool {
        self != Agent::Pi
    }

    /// The arguments that continue session `id`, whose transcript is `file`.
    /// Arguments needed whatever is being started, given the account's folder.
    /// Codex puts its background server's socket in that folder and fails to
    /// start when the socket's path does not fit in the 108 bytes a socket
    /// address has, so it then has to run without that server.
    pub fn start_args(self, home: &std::path::Path) -> &'static [&'static str] {
        const SOCKET: &str = "/app-server-control/app-server-control.sock";
        if self == Agent::Codex && home.as_os_str().len() + SOCKET.len() >= 108 {
            &["--no-daemon"]
        } else {
            &[]
        }
    }

    pub fn resume_args(self, id: &str, file: Option<&std::path::Path>) -> Vec<String> {
        match self {
            Agent::Claude => vec!["--resume".into(), id.into()],
            Agent::Codex => vec!["resume".into(), id.into()],
            // Pi opens a session by its file.
            Agent::Pi => vec!["--session".into(), file.map_or_else(|| id.to_string(), |f| f.to_string_lossy().to_string())],
        }
    }
}

/// The account's agent; Claude for an unknown account, as before accounts had
/// one.
pub fn of(account: &str) -> Agent {
    crate::profiles::get_profile(account).map(|p| p.agent).unwrap_or_default()
}

/// Where the account's agent keeps its data: tayson's folder for the account,
/// unless the account points at an existing one.
pub fn home(account: &str) -> PathBuf {
    crate::profiles::get_profile(account)
        .ok()
        .and_then(|p| p.home)
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::profile_dir(account))
}

/// The arguments that continue `account`'s session `id`.
pub fn resume_args(account: &str, id: &str) -> Vec<String> {
    let file = crate::session::session_file_path(account, id);
    of(account).resume_args(id, file.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_skips_its_background_server_only_when_the_path_is_too_long() {
        let home = |len: usize| std::path::PathBuf::from("h".repeat(len));
        assert!(Agent::Codex.start_args(&home(64)).is_empty());
        assert_eq!(Agent::Codex.start_args(&home(65)), ["--no-daemon"]);
        assert!(Agent::Claude.start_args(&home(200)).is_empty() && Agent::Pi.start_args(&home(200)).is_empty());
    }

    #[test]
    fn each_agent_resumes_its_own_way() {
        assert_eq!(Agent::Claude.resume_args("a", None), ["--resume", "a"]);
        assert_eq!(Agent::Codex.resume_args("a", None), ["resume", "a"]);
        assert_eq!(Agent::Pi.resume_args("a", Some(std::path::Path::new("s.jsonl"))), ["--session", "s.jsonl"]);
    }

    #[test]
    fn names_round_trip() {
        for a in Agent::ALL {
            assert_eq!(Agent::parse(a.id()), Some(a));
            assert_eq!(serde_json::to_string(&a).unwrap(), format!("\"{}\"", a.id()));
        }
        assert_eq!(Agent::parse(" Codex "), Some(Agent::Codex));
        assert_eq!(Agent::parse("vim"), None);
    }
}
