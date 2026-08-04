//! Minimal YouTrack REST client (blocking, ureq).
//!
//! Works against YouTrack Server and InCloud. Three things differ from Jira
//! and shape this module:
//!
//! - **No transition API.** YouTrack moves an issue by setting its `State`
//!   field, so `transitions()` lists the State bundle's values and
//!   `apply_transition()` applies a `State: {...}` command.
//! - **Fields are custom fields.** Type, Priority, State and Assignee all
//!   arrive in one `customFields` array keyed by name, not as fixed keys.
//! - **No status categories.** Jira's new/indeterminate/done drives the badge
//!   colour in `ui.rs`; YouTrack only marks a state resolved, so the rest is
//!   inferred (see `status_category`).

use crate::backend::{Issue, Transition};
use serde_json::Value;

#[derive(Clone)]
pub struct YouTrackClient {
    base: String,
    auth_header: String,
    max_results: u32,
    agent: ureq::Agent,
}

/// Field selector for issue reads. YouTrack returns only what is asked for,
/// and `value` is polymorphic across field types, so every shape we read from
/// (enum, user, state) is listed here.
const FIELDS: &str = "idReadable,summary,description,updated,\
reporter(login,fullName),tags(name),\
customFields(name,value(name,login,fullName,isResolved))";

/// Selector for the State field's allowed values.
const BUNDLE_FIELDS: &str =
    "name,projectCustomField(field(name),bundle(values(name,isResolved)))";

impl YouTrackClient {
    pub fn new(cfg: &crate::config::Config) -> Result<Self, String> {
        let yt = cfg.youtrack()?;
        let token = cfg.resolve_token()?;
        // YouTrack permanent tokens are always bearer; there is no basic-auth
        // equivalent, so unlike [jira] there is no `auth` knob to honour.
        Ok(Self {
            base: yt.base_url.clone(),
            auth_header: format!("Bearer {token}"),
            max_results: yt.max_results.max(1),
            agent: ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(20))
                .build(),
        })
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let mut req = self
            .agent
            .get(&format!("{}{}", self.base, path))
            .set("Authorization", &self.auth_header)
            .set("Accept", "application/json");
        for (k, v) in query {
            req = req.query(k, v);
        }
        Self::finish(req.call())
    }

    fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let req = self
            .agent
            .post(&format!("{}{}", self.base, path))
            .set("Authorization", &self.auth_header)
            .set("Accept", "application/json");
        Self::finish(req.send_json(body))
    }

    fn finish(res: Result<ureq::Response, ureq::Error>) -> Result<Value, String> {
        match res {
            Ok(resp) => {
                let text = resp.into_string().map_err(|e| format!("read body: {e}"))?;
                if text.trim().is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_str(&text).map_err(|e| format!("bad JSON from YouTrack: {e}"))
            }
            Err(ureq::Error::Status(code, resp)) => {
                let body = resp.into_string().unwrap_or_default();
                Err(format!("HTTP {code}: {}", extract_error(&body)))
            }
            Err(e) => Err(format!("request failed: {e}")),
        }
    }

    pub fn search(&self, query: &str) -> Result<Vec<Issue>, String> {
        let top = self.max_results.to_string();
        let v = self.get(
            "/api/issues",
            &[("query", query), ("fields", FIELDS), ("$top", &top)],
        )?;
        Ok(v.as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|i| self.parse_issue(i))
            .collect())
    }

    /// YouTrack links children through the Subtask link type; the reverse
    /// direction of "parent for" is "subtask of".
    pub fn children(&self, key: &str) -> Result<Vec<Issue>, String> {
        self.search(&format!("subtask of: {key} sort by: created asc"))
    }

    fn parse_issue(&self, v: &Value) -> Issue {
        let key = v["idReadable"].as_str().unwrap_or("?").to_string();
        let state = custom_field(v, "State");
        // `isResolved` sits on the value object; unwrap one level if the
        // project models State as a multi-value field.
        let resolved = match &state {
            Value::Array(items) => items.first().and_then(|s| s["isResolved"].as_bool()),
            other => other["isResolved"].as_bool(),
        };
        let status = field_name(&state);
        Issue {
            url: format!("{}/issue/{}", self.base, key),
            key,
            summary: v["summary"].as_str().unwrap_or("").to_string(),
            status_category: status_category(&status, resolved),
            status,
            issue_type: field_name(&custom_field(v, "Type")),
            priority: field_name(&custom_field(v, "Priority")),
            assignee: person(&custom_field(v, "Assignee")),
            reporter: person(&v["reporter"]),
            updated: format_millis(v["updated"].as_i64()),
            labels: v["tags"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|t| t["name"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            description: v["description"].as_str().unwrap_or("").to_string(),
        }
    }

    /// The State field's allowed values. There is no per-issue legality check
    /// in the REST API the way Jira's transition list gives one, so this is
    /// every value in the bundle.
    pub fn transitions(&self, key: &str) -> Result<Vec<Transition>, String> {
        let v = self.get(
            &format!("/api/issues/{key}/customFields"),
            &[("fields", BUNDLE_FIELDS)],
        )?;
        let fields = v.as_array().cloned().unwrap_or_default();
        let state = fields
            .iter()
            .find(|f| {
                f["projectCustomField"]["field"]["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case("state"))
            })
            .ok_or_else(|| format!("{key} has no State field"))?;
        let values = state["projectCustomField"]["bundle"]["values"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if values.is_empty() {
            return Err(format!("{key}: State field has no values"));
        }
        Ok(values
            .iter()
            .filter_map(|s| s["name"].as_str())
            .map(|name| Transition {
                // No transition ids in YouTrack — the state name *is* the
                // handle, and `apply_transition` renders it into a command.
                id: name.to_string(),
                name: name.to_string(),
                to_status: name.to_string(),
            })
            .collect())
    }

    pub fn apply_transition(&self, key: &str, transition_id: &str) -> Result<(), String> {
        self.post(
            "/api/commands",
            serde_json::json!({
                "query": state_command(transition_id),
                "issues": [{ "idReadable": key }],
            }),
        )?;
        Ok(())
    }
}

/// `State In Progress` — command syntax, which is not the query syntax used
/// for filters: a command takes the value bare and matches it greedily to the
/// end of the field. The `Field: value` and `{braced value}` forms are query
/// syntax and are rejected here with "State expected: {...}". Multi-word
/// values and apostrophes ("Won't fix") need no quoting.
fn state_command(state: &str) -> String {
    format!("State {state}")
}

/// Pull one custom field's `value` out of the flat `customFields` array.
fn custom_field(issue: &Value, name: &str) -> Value {
    issue["customFields"]
        .as_array()
        .and_then(|fields| {
            fields
                .iter()
                .find(|f| f["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        })
        .map(|f| f["value"].clone())
        .unwrap_or(Value::Null)
}

/// Custom field values are polymorphic: single-value fields arrive as an
/// object, multi-value fields (Assignee, Subsystem, Sprints…) as an array of
/// them, and unset fields as null or `[]`. Render each element with `label`
/// and join, so a field that is single-valued in one project and multi-valued
/// in another both display.
fn join_values(v: &Value, label: fn(&Value) -> Option<&str>) -> String {
    let names: Vec<&str> = match v {
        Value::Array(items) => items.iter().filter_map(label).collect(),
        other => label(other).into_iter().collect(),
    };
    if names.is_empty() {
        "—".to_string()
    } else {
        names.join(", ")
    }
}

/// Enum-ish field values carry `name`.
fn field_name(v: &Value) -> String {
    join_values(v, |x| x["name"].as_str())
}

fn person(v: &Value) -> String {
    join_values(v, |x| {
        x["fullName"].as_str().or_else(|| x["login"].as_str())
    })
}

/// Map a YouTrack state onto Jira's status categories, which is what the list
/// colouring in `ui.rs` keys off. `isResolved` gives "done" exactly; the
/// open/in-flight split has no YouTrack equivalent and is inferred from the
/// conventional names of untouched states, defaulting to in-progress.
fn status_category(status: &str, resolved: Option<bool>) -> String {
    if resolved == Some(true) {
        return "done".into();
    }
    const UNSTARTED: [&str; 7] = [
        "open",
        "submitted",
        "backlog",
        "to do",
        "todo",
        "planned",
        "new",
    ];
    if UNSTARTED.iter().any(|s| status.eq_ignore_ascii_case(s)) {
        "new".into()
    } else {
        "indeterminate".into()
    }
}

/// YouTrack timestamps are epoch milliseconds; Jira hands the UI a
/// `YYYY-MM-DD HH:MM` string, so match that. UTC, no dependency on a date
/// crate (civil-from-days, Howard Hinnant's algorithm).
fn format_millis(ms: Option<i64>) -> String {
    let Some(ms) = ms else { return String::new() };
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        tod / 3600,
        (tod % 3600) / 60
    )
}

/// YouTrack error payloads look like {"error":"...","error_description":"..."}.
fn extract_error(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let desc = v["error_description"].as_str().unwrap_or_default();
        let err = v["error"].as_str().unwrap_or_default();
        let joined = match (err.is_empty(), desc.is_empty()) {
            (false, false) => format!("{err}: {desc}"),
            (false, true) => err.to_string(),
            (true, false) => desc.to_string(),
            (true, true) => String::new(),
        };
        if !joined.is_empty() {
            return joined;
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "no error body".into()
    } else {
        trimmed.chars().take(300).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        serde_json::json!({
            "idReadable": "APP-42",
            "summary": "Fix the thing",
            "description": "line one\nline two",
            "updated": 1_754_300_000_000i64,
            "reporter": { "login": "bob", "fullName": "Bob Builder" },
            "tags": [{ "name": "backend" }, { "name": "urgent" }],
            "customFields": [
                { "name": "State", "value": { "name": "In Progress", "isResolved": false } },
                { "name": "Type", "value": { "name": "Bug" } },
                { "name": "Priority", "value": { "name": "Critical" } },
                { "name": "Assignee", "value": [{ "login": "ann", "fullName": "Ann Dev" }] }
            ]
        })
    }

    fn client() -> YouTrackClient {
        YouTrackClient {
            base: "https://yt.example.com".into(),
            auth_header: "Bearer x".into(),
            max_results: 50,
            agent: ureq::AgentBuilder::new().build(),
        }
    }

    #[test]
    fn parses_custom_fields_into_issue() {
        let issue = client().parse_issue(&sample());
        assert_eq!(issue.key, "APP-42");
        assert_eq!(issue.summary, "Fix the thing");
        assert_eq!(issue.status, "In Progress");
        assert_eq!(issue.status_category, "indeterminate");
        assert_eq!(issue.issue_type, "Bug");
        assert_eq!(issue.priority, "Critical");
        assert_eq!(issue.assignee, "Ann Dev");
        assert_eq!(issue.reporter, "Bob Builder");
        assert_eq!(issue.labels, vec!["backend", "urgent"]);
        assert_eq!(issue.url, "https://yt.example.com/issue/APP-42");
    }

    #[test]
    fn missing_fields_fall_back_rather_than_panicking() {
        let issue = client().parse_issue(&serde_json::json!({ "idReadable": "APP-1" }));
        assert_eq!(issue.key, "APP-1");
        assert_eq!(issue.summary, "");
        assert_eq!(issue.priority, "—");
        assert_eq!(issue.assignee, "—");
        assert_eq!(issue.updated, "");
        assert!(issue.labels.is_empty());
    }

    #[test]
    fn multi_value_fields_arrive_as_arrays() {
        // Assignee, Subsystem and Sprints come back as arrays on a real
        // instance even when they hold a single value.
        let mut v = sample();
        v["customFields"][3]["value"] = serde_json::json!([
            { "login": "ann", "fullName": "Ann Dev" },
            { "login": "bo", "fullName": "Bo Ops" }
        ]);
        assert_eq!(client().parse_issue(&v).assignee, "Ann Dev, Bo Ops");

        // Empty array is an unset field, not a blank name.
        v["customFields"][3]["value"] = serde_json::json!([]);
        assert_eq!(client().parse_issue(&v).assignee, "—");
    }

    #[test]
    fn state_as_array_still_resolves_category() {
        let mut v = sample();
        v["customFields"][0]["value"] =
            serde_json::json!([{ "name": "Done", "isResolved": true }]);
        let issue = client().parse_issue(&v);
        assert_eq!(issue.status, "Done");
        assert_eq!(issue.status_category, "done");
    }

    #[test]
    fn status_category_uses_resolved_then_name() {
        assert_eq!(status_category("Fixed", Some(true)), "done");
        assert_eq!(status_category("Open", Some(false)), "new");
        assert_eq!(status_category("BACKLOG", None), "new");
        assert_eq!(status_category("In Review", Some(false)), "indeterminate");
    }

    #[test]
    fn state_command_uses_bare_command_syntax() {
        // Query syntax (`State: {In Progress}`) is rejected by /api/commands.
        assert_eq!(state_command("In Progress"), "State In Progress");
        assert_eq!(state_command("Won't fix"), "State Won't fix");
        assert_eq!(state_command("Submitted"), "State Submitted");
    }

    #[test]
    fn millis_format_as_utc_minutes() {
        assert_eq!(format_millis(Some(0)), "1970-01-01 00:00");
        assert_eq!(format_millis(Some(1_754_300_000_000)), "2025-08-04 09:33");
        assert_eq!(format_millis(None), "");
    }

    #[test]
    fn error_payload_is_extracted() {
        let body = r#"{"error":"Not Found","error_description":"Issue not found"}"#;
        assert_eq!(extract_error(body), "Not Found: Issue not found");
        assert_eq!(extract_error("plain"), "plain");
        assert_eq!(extract_error(""), "no error body");
    }
}
