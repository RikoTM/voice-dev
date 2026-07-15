use crate::voice_service::VoiceService;
use serde_json::{json, Value};
use std::io::{self, Read, Write};

pub fn run_hook(name: &str) -> io::Result<()> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let event = serde_json::from_str::<Value>(&input).unwrap_or_else(|error| {
        eprintln!("[voice hook] could not parse hook input: {error}");
        json!({})
    });
    let output = match handle_hook(name, &event) {
        Ok(output) => output,
        Err(error) => {
            eprintln!("[voice hook] {error}");
            json!({})
        }
    };
    serde_json::to_writer(io::stdout().lock(), &output)?;
    io::stdout().write_all(b"\n")
}

fn handle_hook(name: &str, event: &Value) -> io::Result<Value> {
    let Some(mut service) = VoiceService::from_active_state()? else {
        return Ok(json!({}));
    };
    match name {
        "permission-request" => handle_permission_request(&mut service, event),
        "stop" => handle_stop(&mut service, event),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown Codex hook {name:?}"),
        )),
    }
}

fn handle_permission_request(service: &mut VoiceService, event: &Value) -> io::Result<Value> {
    let description = approval_description(event);
    let Some(approved) = service.request_approval(&description)? else {
        return Ok(json!({}));
    };
    let decision = if approved {
        json!({"behavior": "allow"})
    } else {
        json!({"behavior": "deny", "message": "Denied by exact voice decision."})
    };
    Ok(json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision
        }
    }))
}

fn handle_stop(service: &mut VoiceService, event: &Value) -> io::Result<Value> {
    if service.speak_responses_enabled() {
        if let Some(message) = event.get("last_assistant_message").and_then(Value::as_str) {
            service.speak_completion_if_needed(message)?;
        }
    }
    Ok(json!({}))
}

fn approval_description(event: &Value) -> String {
    let tool = event
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("a tool");
    let input = event.get("tool_input").unwrap_or(&Value::Null);
    let operation = input
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| input.get("description").and_then(Value::as_str));
    match operation {
        Some(operation) => format!("Codex wants to use {tool}: {operation}"),
        None => format!("Codex wants to use {tool}. Review the terminal for full details."),
    }
}

#[cfg(test)]
mod tests {
    use super::approval_description;
    use serde_json::json;

    #[test]
    fn describes_permission_requests_without_assuming_a_command_shape() {
        assert_eq!(
            approval_description(&json!({
                "tool_name": "Bash",
                "tool_input": {"command": "cargo test"}
            })),
            "Codex wants to use Bash: cargo test"
        );
        assert_eq!(
            approval_description(&json!({"tool_name": "mcp__example__write"})),
            "Codex wants to use mcp__example__write. Review the terminal for full details."
        );
    }
}
