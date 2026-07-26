use super::{Harness, HarnessError};
use crate::domain::{
    AttentionKind, AttentionRequest, AttentionResponse, Choice, HarnessEvent, Question, Session,
    SessionConfig,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

enum PendingRequest {
    Command {
        wire_id: Value,
    },
    File {
        wire_id: Value,
    },
    Questions {
        wire_id: Value,
        question_ids: Vec<String>,
    },
}

fn spawn_output_reader(output: ChildStdout) -> Receiver<Result<Value, HarnessError>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = String::new();
            match output.read_line(&mut line) {
                Ok(0) => {
                    let _ = sender.send(Err(HarnessError(
                        "Codex App Server closed its output".into(),
                    )));
                    break;
                }
                Ok(_) => match serde_json::from_str(&line) {
                    Ok(message) => {
                        if sender.send(Ok(message)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(HarnessError(error.to_string())));
                        break;
                    }
                },
                Err(error) => {
                    let _ = sender.send(Err(HarnessError(error.to_string())));
                    break;
                }
            }
        }
    });
    receiver
}

pub struct CodexHarness {
    child: Child,
    input: ChildStdin,
    output: Receiver<Result<Value, HarnessError>>,
    next_id: u64,
    queued: VecDeque<Value>,
    pending: HashMap<String, PendingRequest>,
    last_agent_message: String,
    active_turn_id: Option<String>,
}

impl CodexHarness {
    pub fn spawn() -> Result<Self, HarnessError> {
        let mut child = Command::new("codex")
            .args(["app-server", "--listen", "stdio://"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| HarnessError(format!("could not start Codex App Server: {error}")))?;

        let input = child
            .stdin
            .take()
            .ok_or_else(|| HarnessError("Codex App Server stdin was unavailable".into()))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| HarnessError("Codex App Server stdout was unavailable".into()))?;
        let output = spawn_output_reader(output);

        let mut harness = Self {
            child,
            input,
            output,
            next_id: 1,
            queued: VecDeque::new(),
            pending: HashMap::new(),
            last_agent_message: String::new(),
            active_turn_id: None,
        };
        harness.initialize()?;
        Ok(harness)
    }

    fn initialize(&mut self) -> Result<(), HarnessError> {
        let id = self.request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "voice_dev",
                    "title": "Voice Dev",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )?;
        self.wait_for_response(id)?;
        self.notify("initialized", json!({}))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<u64, HarnessError> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({"method": method, "id": id, "params": params}))?;
        Ok(id)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), HarnessError> {
        self.write(&json!({"method": method, "params": params}))
    }

    fn write(&mut self, message: &Value) -> Result<(), HarnessError> {
        serde_json::to_writer(&mut self.input, message)?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        Ok(())
    }

    fn read_wire_message(&mut self) -> Result<Value, HarnessError> {
        self.output
            .recv()
            .map_err(|_| HarnessError("Codex App Server output reader stopped".into()))?
    }

    fn wait_for_response(&mut self, id: u64) -> Result<Value, HarnessError> {
        loop {
            let message = self.read_wire_message()?;
            if message.get("id").and_then(Value::as_u64) == Some(id)
                && (message.get("result").is_some() || message.get("error").is_some())
            {
                if let Some(error) = message.get("error") {
                    return Err(HarnessError(format!("Codex protocol error: {error}")));
                }
                return Ok(message["result"].clone());
            }
            self.queued.push_back(message);
        }
    }

    fn attention_id(wire_id: &Value) -> String {
        match wire_id {
            Value::String(value) => value.clone(),
            _ => wire_id.to_string(),
        }
    }

    fn parse_message(&mut self, message: Value) -> Result<Option<HarnessEvent>, HarnessError> {
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        match method {
            Some("item/agentMessage/delta") => {
                let delta = params["delta"].as_str().unwrap_or_default().to_owned();
                self.last_agent_message.push_str(&delta);
                Ok(Some(HarnessEvent::OutputDelta(delta)))
            }
            Some("item/completed") => {
                let item = &params["item"];
                if item["type"].as_str() == Some("agentMessage") {
                    if let Some(text) = item["text"].as_str() {
                        self.last_agent_message = text.to_owned();
                    }
                }
                Ok(None)
            }
            Some("turn/completed") => {
                self.active_turn_id = None;
                let status = params["turn"]["status"].as_str().unwrap_or("failed");
                if status == "completed" {
                    let summary = std::mem::take(&mut self.last_agent_message);
                    Ok(Some(HarnessEvent::Completed { summary }))
                } else if status == "interrupted" {
                    self.last_agent_message.clear();
                    Ok(Some(HarnessEvent::Interrupted))
                } else {
                    let message = params["turn"]["error"]["message"]
                        .as_str()
                        .unwrap_or(status)
                        .to_owned();
                    Ok(Some(HarnessEvent::Failed { message }))
                }
            }
            Some("item/commandExecution/requestApproval") => {
                let wire_id = message["id"].clone();
                let id = Self::attention_id(&wire_id);
                let command = params["command"]
                    .as_str()
                    .unwrap_or("an unspecified command");
                let reason = params["reason"].as_str().map(str::to_owned);
                self.pending
                    .insert(id.clone(), PendingRequest::Command { wire_id });
                Ok(Some(HarnessEvent::AttentionRequired(AttentionRequest {
                    id,
                    kind: AttentionKind::CommandApproval,
                    summary: format!("Codex wants to run: {command}"),
                    details: reason,
                    choices: approval_choices(),
                    questions: vec![],
                })))
            }
            Some("item/fileChange/requestApproval") => {
                let wire_id = message["id"].clone();
                let id = Self::attention_id(&wire_id);
                let reason = params["reason"].as_str().map(str::to_owned);
                self.pending
                    .insert(id.clone(), PendingRequest::File { wire_id });
                Ok(Some(HarnessEvent::AttentionRequired(AttentionRequest {
                    id,
                    kind: AttentionKind::FileApproval,
                    summary: "Codex wants approval to change files.".into(),
                    details: reason,
                    choices: approval_choices(),
                    questions: vec![],
                })))
            }
            Some("item/tool/requestUserInput") => {
                let wire_id = message["id"].clone();
                let id = Self::attention_id(&wire_id);
                let questions = parse_questions(&params);
                let question_ids = questions.iter().map(|q| q.id.clone()).collect();
                self.pending.insert(
                    id.clone(),
                    PendingRequest::Questions {
                        wire_id,
                        question_ids,
                    },
                );
                Ok(Some(HarnessEvent::AttentionRequired(AttentionRequest {
                    id,
                    kind: AttentionKind::Question,
                    summary: "Codex needs your input.".into(),
                    details: None,
                    choices: vec![],
                    questions,
                })))
            }
            Some("warning") => Ok(Some(HarnessEvent::Status(
                params["message"]
                    .as_str()
                    .unwrap_or("Codex warning")
                    .to_owned(),
            ))),
            Some("error") => Ok(Some(HarnessEvent::Failed {
                message: params["error"]["message"]
                    .as_str()
                    .unwrap_or("Unknown Codex error")
                    .to_owned(),
            })),
            _ => Ok(None),
        }
    }
}

impl Harness for CodexHarness {
    fn provider(&self) -> &'static str {
        "codex"
    }

    fn start_session(&mut self, config: &SessionConfig) -> Result<Session, HarnessError> {
        let cwd = config.cwd.canonicalize().map_err(|error| {
            HarnessError(format!("cannot use {}: {error}", config.cwd.display()))
        })?;
        let id = self.request(
            "thread/start",
            json!({
                "cwd": cwd,
                "sandbox": config.sandbox.as_codex_value(),
                "approvalPolicy": "on-request",
                "approvalsReviewer": "user"
            }),
        )?;
        let result = self.wait_for_response(id)?;
        let thread_id = result["thread"]["id"]
            .as_str()
            .ok_or_else(|| HarnessError("Codex did not return a thread id".into()))?;
        Ok(Session {
            id: thread_id.to_owned(),
            provider: self.provider().to_owned(),
        })
    }

    fn start_turn(&mut self, session: &Session, prompt: &str) -> Result<(), HarnessError> {
        self.last_agent_message.clear();
        let id = self.request(
            "turn/start",
            json!({
                "threadId": session.id,
                "input": [{"type": "text", "text": prompt}]
            }),
        )?;
        let result = self.wait_for_response(id)?;
        self.active_turn_id = Some(
            result["turn"]["id"]
                .as_str()
                .ok_or_else(|| HarnessError("Codex did not return a turn id".into()))?
                .to_owned(),
        );
        Ok(())
    }

    fn steer_turn(&mut self, session: &Session, prompt: &str) -> Result<(), HarnessError> {
        let turn_id = self
            .active_turn_id
            .as_deref()
            .ok_or_else(|| HarnessError("there is no active Codex turn to steer".into()))?;
        let id = self.request(
            "turn/steer",
            json!({
                "threadId": session.id,
                "expectedTurnId": turn_id,
                "input": [{"type": "text", "text": prompt}]
            }),
        )?;
        self.wait_for_response(id)?;
        Ok(())
    }

    fn interrupt_turn(&mut self, session: &Session) -> Result<(), HarnessError> {
        let turn_id = self
            .active_turn_id
            .as_deref()
            .ok_or_else(|| HarnessError("there is no active Codex turn to interrupt".into()))?;
        let id = self.request(
            "turn/interrupt",
            json!({"threadId": session.id, "turnId": turn_id}),
        )?;
        self.wait_for_response(id)?;
        Ok(())
    }

    fn next_event_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<HarnessEvent>, HarnessError> {
        let deadline = Instant::now() + timeout;
        loop {
            let message = match self.queued.pop_front() {
                Some(message) => message,
                None => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    match self.output.recv_timeout(remaining) {
                        Ok(message) => message?,
                        Err(RecvTimeoutError::Timeout) => return Ok(None),
                        Err(RecvTimeoutError::Disconnected) => {
                            return Err(HarnessError(
                                "Codex App Server output reader stopped".into(),
                            ))
                        }
                    }
                }
            };
            if let Some(event) = self.parse_message(message)? {
                return Ok(Some(event));
            }
        }
    }

    fn respond(&mut self, response: AttentionResponse) -> Result<(), HarnessError> {
        let pending = self.pending.remove(&response.request_id).ok_or_else(|| {
            HarnessError(format!("unknown attention request {}", response.request_id))
        })?;

        let (wire_id, result) = match pending {
            PendingRequest::Command { wire_id } | PendingRequest::File { wire_id } => {
                let decision = match response.choice.as_deref() {
                    Some("approve-once") => "accept",
                    Some("approve-session") => "acceptForSession",
                    Some("cancel") => "cancel",
                    _ => "decline",
                };
                (wire_id, json!({"decision": decision}))
            }
            PendingRequest::Questions {
                wire_id,
                question_ids,
            } => {
                let answers = question_ids
                    .into_iter()
                    .map(|id| {
                        let values = response.answers.get(&id).cloned().unwrap_or_default();
                        (id, json!({"answers": values}))
                    })
                    .collect::<serde_json::Map<String, Value>>();
                (wire_id, json!({"answers": answers}))
            }
        };
        self.write(&json!({"id": wire_id, "result": result}))
    }
}

impl Drop for CodexHarness {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn approval_choices() -> Vec<Choice> {
    vec![
        Choice {
            id: "approve-once".into(),
            label: "Approve once".into(),
            description: Some("Allow only this operation.".into()),
        },
        Choice {
            id: "approve-session".into(),
            label: "Approve for session".into(),
            description: Some("Allow matching operations for this session.".into()),
        },
        Choice {
            id: "deny".into(),
            label: "Deny".into(),
            description: None,
        },
        Choice {
            id: "cancel".into(),
            label: "Deny and stop".into(),
            description: None,
        },
    ]
}

fn parse_questions(params: &Value) -> Vec<Question> {
    params["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| {
            Some(Question {
                id: value["id"].as_str()?.to_owned(),
                prompt: value["question"].as_str()?.to_owned(),
                secret: value["isSecret"].as_bool().unwrap_or(false),
                choices: value["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|option| {
                        Some(Choice {
                            id: option["label"].as_str()?.to_owned(),
                            label: option["label"].as_str()?.to_owned(),
                            description: option["description"].as_str().map(str::to_owned),
                        })
                    })
                    .collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_questions;
    use serde_json::json;

    #[test]
    fn maps_codex_questions_to_provider_neutral_questions() {
        let questions = parse_questions(&json!({
            "questions": [{
                "id": "scope",
                "header": "Scope",
                "question": "Which implementation?",
                "options": [{"label": "Small", "description": "Minimal change"}]
            }]
        }));

        assert_eq!(questions[0].id, "scope");
        assert_eq!(questions[0].choices[0].label, "Small");
    }
}
