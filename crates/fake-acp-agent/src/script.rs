//! Script definition and parsing for `fake-acp-agent`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

/// Top-level script describing the turns for a fake agent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Script {
    pub sessions: Sessions,
}

impl<'de> Deserialize<'de> for Script {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wrapped {
            sessions: Sessions,
        }

        // The shape picks the format, so that a mistake inside the script is reported as such: an
        // untagged enum would only say that no format matched, or fall back to an empty script.
        let value = serde_json::Value::deserialize(deserializer)?;
        let sessions = if value.is_array() {
            serde_json::from_value(value).map(|new| Sessions {
                new,
                loaded: Vec::new(),
            })
        } else if value.get("sessions").is_some() {
            serde_json::from_value(value).map(|wrapped: Wrapped| wrapped.sessions)
        } else {
            serde_json::from_value(value)
        };
        sessions
            .map(|sessions| Script { sessions })
            .map_err(D::Error::custom)
    }
}

/// Scripted sessions divided into first-run (`new`) and resumed (`loaded`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Sessions {
    #[serde(default)]
    pub new: Vec<Turn>,
    #[serde(default)]
    pub loaded: Vec<Turn>,
}

/// A prompt turn comprising a sequence of steps.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Turn {
    pub steps: Vec<Step>,
}

impl<'de> Deserialize<'de> for Turn {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wrapped {
            steps: Vec<Step>,
        }

        // Dispatches on the shape like `Script`.
        let value = serde_json::Value::deserialize(deserializer)?;
        let steps = if value.is_array() {
            serde_json::from_value(value)
        } else {
            serde_json::from_value(value).map(|wrapped: Wrapped| wrapped.steps)
        };
        steps.map(|steps| Turn { steps }).map_err(D::Error::custom)
    }
}

/// Individual step in a turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Say(String),
    Think(String),
    ToolCall(ToolCallStep),
    Shell(String),
    /// Runs the command like `shell` and says its stdout, so a test can see what it found.
    SayShell(String),
    /// Runs the command like `shell` and saves its trimmed stdout as `${<name>}` for later `mcp`
    /// steps, for a value only the workspace knows (a commit SHA).
    ShellVar(ShellVarStep),
    Fetch(FetchStep),
    Mcp(McpStep),
    Plan(PlanStep),
    /// Sends an ACP `usage_update`: the context window's fill, not per-turn tokens.
    UsageUpdate(UsageUpdateStep),
    Model(crate::model::ModelStep),
    End(EndStep),
    /// Plays its steps only if the text of the turn's prompt contains `prompt_contains`, so one
    /// script serves tasks and messages that need different answers.
    When(WhenStep),
}

/// Steps that are played only for a prompt with certain text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WhenStep {
    pub prompt_contains: String,
    pub steps: Vec<Step>,
}

impl Step {
    /// The steps to play for a prompt with `prompt` as text: `when` steps are replaced by their
    /// steps if the prompt matches and dropped otherwise.
    pub fn expand(steps: Vec<Self>, prompt: &str) -> Vec<Self> {
        steps
            .into_iter()
            .flat_map(|step| match step {
                Self::When(when) if prompt.contains(&when.prompt_contains) => {
                    Self::expand(when.steps, prompt)
                }
                Self::When(_) => Vec::new(),
                other => vec![other],
            })
            .collect()
    }
}

/// Scripted tool call details.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ToolCallStep {
    #[serde(default = "default_call_id")]
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub input: serde_json::Value,
    #[serde(default)]
    pub output: Option<serde_json::Value>,
    #[serde(default)]
    pub status: Option<String>,
}

fn default_call_id() -> String {
    "call_1".to_string()
}

/// Shell command whose output is saved as a variable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShellVarStep {
    pub shell: String,
    /// Variable name.
    pub save: String,
}

/// Scripted HTTP(S) GET with `curl`, which uses the sandbox's proxy settings. Retried once a
/// second until it succeeds or `timeout_seconds` have passed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FetchStep {
    pub url: String,
    #[serde(default = "default_fetch_timeout")]
    pub timeout_seconds: u64,
    /// One attempt limited by `timeout_seconds` instead of retries, so the outcome is that of
    /// one connection (a held one, for example).
    #[serde(default)]
    pub single_attempt: bool,
}

fn default_fetch_timeout() -> u64 {
    60
}

/// Scripted MCP call. A string argument `${name}` is replaced by the value saved as `name` by an
/// earlier call of the turn. Every `${name}` in `tool` is replaced by the variable `name`, which
/// is also set by a marker `[name=value]` in the turn's prompt (`prompt_vars`), so a test can name
/// the servers it registered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpStep {
    pub server: String,
    /// The tool name, with `${name}` placeholders.
    pub tool: String,
    #[serde(default)]
    pub args: serde_json::Value,
    /// Reports the call with its arguments, as a real harness does. Off by default: most e2e
    /// tests look for output in the transcript, which the command in the arguments would match.
    #[serde(default)]
    pub report_input: bool,
    /// Variable name to JSON pointer into the call's structured result, saved for later calls.
    #[serde(default)]
    pub save: BTreeMap<String, String>,
    /// Calls the tool again while it answers with an error (or the call fails), for a result that
    /// needs time on the control plane, such as a pull request that opens asynchronously.
    #[serde(default)]
    pub retry: Option<RetryStep>,
}

/// How often and how long between calls an `mcp` step is repeated.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RetryStep {
    /// Calls in total, the first one included.
    pub attempts: u32,
    /// Seconds between two calls.
    pub delay_seconds: u64,
}

/// Context window fill of a `usage_update` step.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UsageUpdateStep {
    pub used: u64,
    pub size: u64,
}

/// Scripted plan details.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct PlanStep {
    #[serde(default)]
    pub entries: Vec<PlanEntryStep>,
}

/// Entry within a scripted plan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanEntryStep {
    pub content: String,
    #[serde(default = "default_plan_status")]
    pub status: String,
}

fn default_plan_status() -> String {
    "completed".to_string()
}

/// End condition of a turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndStep {
    EndTurn,
    Cancelled,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Crash,
    Hang,
    /// Like `hang`, but the agent exits when the turn is cancelled, so the harness fails the
    /// cancel instead of answering it.
    HangThenCrash,
    /// Never ends the turn, not even when it is cancelled: a harness that ignores `session/cancel`.
    HangForever,
    /// Like `hang`, but answers the cancel with `end_turn`: the turn completed on its own.
    HangThenEndTurn,
    RateLimited(RateLimitedStep),
    /// Fail the turn with an ACP error of this shape, such as the rate-limit error Vibe 3.2.4
    /// reports for a 429 of the inference endpoint (task 1.6 of `mistral-vibe-harness`).
    Error(ErrorStep),
}

/// The shape of the ACP error a scripted turn fails with.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ErrorStep {
    /// The JSON-RPC error code.
    pub code: i32,
    /// The error message.
    pub message: String,
    /// The error data, when the harness sends any.
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

/// Rate limit details.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct RateLimitedStep {
    #[serde(default)]
    pub retry_after_seconds: Option<u64>,
}

impl Script {
    /// Parse a script from YAML text.
    pub fn from_yaml_str(yaml: &str) -> anyhow::Result<Self> {
        let script = serde_saphyr::from_str(yaml)?;
        Ok(script)
    }

    /// Load a script from a file (YAML or JSON).
    pub fn load_from_path(path: &Path) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            let script = serde_json::from_str(&content)?;
            Ok(script)
        } else {
            Self::from_yaml_str(&content)
        }
    }
}
