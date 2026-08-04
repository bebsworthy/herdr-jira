//! Tracker-agnostic issue types and backend dispatch.
//!
//! `app.rs` and `ui.rs` only ever see `Issue` / `Transition` and call through
//! `Backend`; each variant owns its own REST client. This is an enum rather
//! than a trait object so `App` stays free of generics and every backend keeps
//! the same `String` error type the UI already renders.

use crate::config::Config;
use crate::jira::JiraClient;
use crate::youtrack::YouTrackClient;

#[derive(Debug, Clone)]
pub struct Issue {
    pub key: String,
    pub summary: String,
    pub status: String,
    pub status_category: String, // "new" | "indeterminate" | "done"
    pub issue_type: String,
    pub priority: String,
    pub assignee: String,
    pub reporter: String,
    pub updated: String,
    pub labels: Vec<String>,
    pub description: String,
    pub url: String,
}

/// A status the selected issue can move to. Jira addresses these by numeric
/// transition id; YouTrack has no transition API and addresses them by the
/// target state name, so `id` is opaque to the caller and only ever handed
/// back to the backend that produced it.
#[derive(Debug, Clone)]
pub struct Transition {
    pub id: String,
    pub name: String,
    pub to_status: String,
}

#[derive(Clone)]
pub enum Backend {
    Jira(JiraClient),
    YouTrack(YouTrackClient),
}

impl Backend {
    pub fn new(cfg: &Config) -> Result<Self, String> {
        match (&cfg.jira, &cfg.youtrack) {
            (Some(_), Some(_)) => {
                Err("config sets both [jira] and [youtrack]; keep exactly one".into())
            }
            (Some(_), None) => Ok(Self::Jira(JiraClient::new(cfg)?)),
            (None, Some(_)) => Ok(Self::YouTrack(YouTrackClient::new(cfg)?)),
            (None, None) => Err("config sets neither [jira] nor [youtrack]".into()),
        }
    }

    /// Tracker name for UI labels, toasts and notifications.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Jira(_) => "Jira",
            Self::YouTrack(_) => "YouTrack",
        }
    }

    pub fn search(&self, query: &str) -> Result<Vec<Issue>, String> {
        match self {
            Self::Jira(c) => c.search(query),
            Self::YouTrack(c) => c.search(query),
        }
    }

    pub fn transitions(&self, key: &str) -> Result<Vec<Transition>, String> {
        match self {
            Self::Jira(c) => c.transitions(key),
            Self::YouTrack(c) => c.transitions(key),
        }
    }

    pub fn apply_transition(&self, key: &str, transition_id: &str) -> Result<(), String> {
        match self {
            Self::Jira(c) => c.apply_transition(key, transition_id),
            Self::YouTrack(c) => c.apply_transition(key, transition_id),
        }
    }

    /// Issues belonging to a parent/epic, oldest first. Each tracker models
    /// this differently, so the query lives with the backend rather than in
    /// the epic-expansion code.
    pub fn children(&self, key: &str) -> Result<Vec<Issue>, String> {
        match self {
            Self::Jira(c) => c.children(key),
            Self::YouTrack(c) => c.children(key),
        }
    }
}
