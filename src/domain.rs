use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub cwd: PathBuf,
    pub sandbox: SandboxMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
}

impl SandboxMode {
    pub fn as_codex_value(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttentionKind {
    CommandApproval,
    FileApproval,
    Question,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub prompt: String,
    pub choices: Vec<Choice>,
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionRequest {
    pub id: String,
    pub kind: AttentionKind,
    pub summary: String,
    pub details: Option<String>,
    pub choices: Vec<Choice>,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionResponse {
    pub request_id: String,
    pub choice: Option<String>,
    pub answers: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessEvent {
    OutputDelta(String),
    Status(String),
    AttentionRequired(AttentionRequest),
    Completed { summary: String },
    Interrupted,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveTurnInput {
    Steer(String),
    Interrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Ready,
    Working,
    Completed,
    Attention,
    Error,
}
