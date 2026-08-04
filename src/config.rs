//! Plugin configuration: loaded from the herdr-managed plugin config dir
//! (`HERDR_PLUGIN_CONFIG_DIR`, falling back to
//! `~/.config/herdr/plugins/config/herdr-jira/config.toml` for standalone runs).

use serde::Deserialize;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    /// Exactly one tracker section must be present. `[jira]` stays the
    /// historical default; `[youtrack]` selects the YouTrack backend.
    #[serde(default)]
    pub jira: Option<JiraConfig>,
    #[serde(default)]
    pub youtrack: Option<YouTrackConfig>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default)]
    pub delegate: DelegateConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JiraConfig {
    pub base_url: String,
    #[serde(default = "default_auth")]
    pub auth: String, // "basic" | "bearer"
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub api_token: String,
    #[serde(default)]
    pub api_token_cmd: String,
    #[serde(default)]
    pub default_project: String,
    #[serde(default = "default_max_results")]
    pub max_results: u32,
}

/// YouTrack authenticates with permanent tokens only, so there is no `auth`
/// or `email` knob here; the rest mirrors [`JiraConfig`].
#[derive(Debug, Clone, Deserialize)]
pub struct YouTrackConfig {
    pub base_url: String,
    #[serde(default)]
    pub api_token: String,
    #[serde(default)]
    pub api_token_cmd: String,
    #[serde(default)]
    pub default_project: String,
    #[serde(default = "default_max_results")]
    pub max_results: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Filter {
    pub name: String,
    /// The tracker query. `query` is the YouTrack-native spelling; `jql` is
    /// kept as the alias so existing Jira configs load unchanged.
    #[serde(alias = "query")]
    pub jql: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchConfig {
    #[serde(default = "default_search_jql", alias = "query")]
    pub jql: String,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self { jql: default_search_jql() }
    }
}

/// One agent binary that can be spawned via `herdr agent start` when
/// delegating with "start new agent".
#[derive(Debug, Clone, Deserialize)]
pub struct SpawnAgent {
    /// Display label and default herdr agent name prefix (e.g. "claude").
    pub name: String,
    /// Argv passed after `--` to `herdr agent start` (e.g. `["claude"]`).
    pub command: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DelegateConfig {
    #[serde(default = "default_prompt")]
    pub prompt: String,
    #[serde(default = "default_true")]
    pub submit: bool,
    #[serde(default = "default_submit_delay")]
    pub submit_delay_ms: u64,
    #[serde(default = "default_max_desc")]
    pub max_description_chars: usize,
    /// Agents offered when starting a new one (not only listing running).
    #[serde(default = "default_spawn_agents")]
    pub agents: Vec<SpawnAgent>,
    /// Preferred cwd prefilled / listed first when starting a new agent.
    #[serde(default)]
    pub default_cwd: String,
    /// Where to put a newly started agent:
    ///   "tab"   — new tab in the chosen workspace (default)
    ///   "right" — split right in the chosen workspace
    ///   "down"  — split down in the chosen workspace
    /// Legacy alias: `split` is accepted with the same values.
    #[serde(default = "default_placement", alias = "split")]
    pub placement: String,
    /// Focus the new agent pane / tab after start.
    #[serde(default)]
    pub focus_new: bool,
    /// Always wait this long after `agent start` before sending the prompt
    /// (gives the CLI time to paint its input). Milliseconds.
    #[serde(default = "default_startup_delay")]
    pub startup_delay_ms: u64,
    /// After the startup delay, wait up to this many ms for the agent to
    /// report `idle` before sending. 0 skips the wait.
    #[serde(default = "default_wait_ready")]
    pub wait_ready_ms: u64,
}

impl Default for DelegateConfig {
    fn default() -> Self {
        Self {
            prompt: default_prompt(),
            submit: true,
            submit_delay_ms: default_submit_delay(),
            max_description_chars: default_max_desc(),
            agents: default_spawn_agents(),
            default_cwd: String::new(),
            placement: default_placement(),
            focus_new: false,
            startup_delay_ms: default_startup_delay(),
            wait_ready_ms: default_wait_ready(),
        }
    }
}

fn default_auth() -> String {
    "basic".into()
}
fn default_max_results() -> u32 {
    50
}
fn default_search_jql() -> String {
    r#"text ~ "{query}" ORDER BY updated DESC"#.into()
}
fn default_search_query_youtrack() -> String {
    "{query} sort by: updated desc".into()
}
fn default_true() -> bool {
    true
}
fn default_submit_delay() -> u64 {
    500
}
fn default_max_desc() -> usize {
    6000
}
fn default_placement() -> String {
    "tab".into()
}
fn default_startup_delay() -> u64 {
    1500
}
fn default_wait_ready() -> u64 {
    30_000
}
fn default_spawn_agents() -> Vec<SpawnAgent> {
    ["claude", "codex", "grok", "cursor", "opencode"]
        .into_iter()
        .map(|name| SpawnAgent {
            name: name.into(),
            command: vec![name.into()],
        })
        .collect()
}
fn default_prompt() -> String {
    "You are asked to work on issue {key}: {summary}\n\n\
     Link: {url}\n\nDescription:\n{description}\n\n\
     Please analyze the issue, implement what it describes, and summarize \
     what you changed when you are done."
        .into()
}

pub fn config_path() -> PathBuf {
    if let Ok(dir) = std::env::var("HERDR_PLUGIN_CONFIG_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("config.toml");
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/herdr/plugins/config/herdr-jira/config.toml")
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let path = config_path();
        let raw = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "cannot read config {}: {e}\n\ncopy config.example.toml there and fill in your tracker credentials",
                path.display()
            )
        })?;
        Self::from_toml(&raw).map_err(|e| format!("{} : {e}", path.display()))
    }

    /// Parse and normalise config text. Split out from `load` so the
    /// per-tracker defaulting is testable without touching the filesystem.
    pub fn from_toml(raw: &str) -> Result<Self, String> {
        let mut cfg: Config =
            toml::from_str(raw).map_err(|e| format!("invalid config: {e}"))?;
        if let Some(jira) = cfg.jira.as_mut() {
            jira.base_url = jira.base_url.trim_end_matches('/').to_string();
        }
        if let Some(yt) = cfg.youtrack.as_mut() {
            yt.base_url = yt.base_url.trim_end_matches('/').to_string();
        }
        // Query syntax is tracker-specific, so the built-in search and starter
        // filters differ per backend. The search default is only replaced when
        // it is still the serde default — an explicit value always wins.
        let youtrack = cfg.youtrack.is_some();
        if youtrack && cfg.search.jql == default_search_jql() {
            cfg.search.jql = default_search_query_youtrack();
        }
        if cfg.filters.is_empty() {
            cfg.filters.push(Filter {
                name: "My open issues".into(),
                jql: if youtrack {
                    "assignee: me #Unresolved sort by: updated desc".into()
                } else {
                    "assignee = currentUser() AND resolution = Unresolved ORDER BY updated DESC"
                        .into()
                },
            });
            let project = cfg.default_project().to_string();
            if !project.is_empty() {
                cfg.filters.push(Filter {
                    name: format!("Project {project}"),
                    jql: if youtrack {
                        "project: {project} sort by: updated desc".into()
                    } else {
                        "project = {project} ORDER BY updated DESC".into()
                    },
                });
            }
        }
        Ok(cfg)
    }

    pub fn jira(&self) -> Result<&JiraConfig, String> {
        self.jira.as_ref().ok_or_else(|| "no [jira] section".into())
    }

    pub fn youtrack(&self) -> Result<&YouTrackConfig, String> {
        self.youtrack
            .as_ref()
            .ok_or_else(|| "no [youtrack] section".into())
    }

    pub fn default_project(&self) -> &str {
        match (&self.jira, &self.youtrack) {
            (Some(j), _) => &j.default_project,
            (_, Some(y)) => &y.default_project,
            _ => "",
        }
    }

    /// Expand {project} in a query template.
    pub fn expand_jql(&self, template: &str) -> String {
        template.replace("{project}", self.default_project())
    }

    /// Resolve the API token from whichever tracker section is configured:
    /// inline value wins, else run `api_token_cmd`.
    pub fn resolve_token(&self) -> Result<String, String> {
        let (inline, cmd, section) = match (&self.jira, &self.youtrack) {
            (Some(j), _) => (j.api_token.trim(), j.api_token_cmd.trim(), "jira"),
            (_, Some(y)) => (y.api_token.trim(), y.api_token_cmd.trim(), "youtrack"),
            _ => return Err("no tracker section configured".into()),
        };
        if !inline.is_empty() {
            return Ok(inline.to_string());
        }
        if cmd.is_empty() {
            return Err(format!(
                "no api_token or api_token_cmd set in [{section}] config"
            ));
        }
        let out = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .output()
            .map_err(|e| format!("api_token_cmd failed to start: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "api_token_cmd exited with {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if token.is_empty() {
            return Err("api_token_cmd produced no output".into());
        }
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JIRA: &str = r#"
[jira]
base_url = "https://acme.atlassian.net/"
email = "a@b.c"
api_token = "t"
default_project = "PROJ"
"#;

    const YOUTRACK: &str = r#"
[youtrack]
base_url = "https://yt.acme.com/"
api_token = "perm:x"
default_project = "APP"
"#;

    #[test]
    fn existing_jira_config_still_loads_unchanged() {
        let cfg = Config::from_toml(JIRA).unwrap();
        let jira = cfg.jira().unwrap();
        assert_eq!(jira.base_url, "https://acme.atlassian.net"); // trailing / trimmed
        assert_eq!(jira.auth, "basic"); // default preserved
        assert_eq!(cfg.resolve_token().unwrap(), "t");
        assert_eq!(cfg.search.jql, default_search_jql());
        assert_eq!(cfg.default_project(), "PROJ");
        // Starter filters keep JQL syntax.
        assert!(cfg.filters[0].jql.contains("currentUser()"));
        assert_eq!(cfg.expand_jql("project = {project}"), "project = PROJ");
    }

    #[test]
    fn youtrack_config_defaults_to_youtrack_syntax() {
        let cfg = Config::from_toml(YOUTRACK).unwrap();
        assert_eq!(cfg.youtrack().unwrap().base_url, "https://yt.acme.com");
        assert_eq!(cfg.resolve_token().unwrap(), "perm:x");
        assert_eq!(cfg.search.jql, default_search_query_youtrack());
        assert_eq!(cfg.filters[0].jql, "assignee: me #Unresolved sort by: updated desc");
        assert_eq!(cfg.filters[1].jql, "project: {project} sort by: updated desc");
        assert_eq!(cfg.expand_jql("project: {project}"), "project: APP");
    }

    #[test]
    fn explicit_search_query_is_not_overridden() {
        let raw = format!("{YOUTRACK}\n[search]\nquery = \"summary: {{query}}\"\n");
        let cfg = Config::from_toml(&raw).unwrap();
        assert_eq!(cfg.search.jql, "summary: {query}");
    }

    #[test]
    fn filter_accepts_both_query_and_jql_keys() {
        let raw = format!("{YOUTRACK}\n[[filters]]\nname = \"A\"\nquery = \"#Unresolved\"\n");
        let cfg = Config::from_toml(&raw).unwrap();
        assert_eq!(cfg.filters[0].jql, "#Unresolved");

        let raw = format!("{JIRA}\n[[filters]]\nname = \"A\"\njql = \"project = X\"\n");
        let cfg = Config::from_toml(&raw).unwrap();
        assert_eq!(cfg.filters[0].jql, "project = X");
    }

    #[test]
    fn missing_token_names_the_configured_section() {
        let cfg = Config::from_toml("[youtrack]\nbase_url = \"https://yt\"\n").unwrap();
        let err = cfg.resolve_token().unwrap_err();
        assert!(err.contains("[youtrack]"), "{err}");
    }
}
