use crate::voice_service::VoiceService;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

pub fn run_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    run(stdin.lock(), stdout.lock())
}

fn run<R: BufRead, W: Write>(reader: R, mut writer: W) -> io::Result<()> {
    let mut server = VoiceMcpServer::new();
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                write_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {"code": -32700, "message": format!("Parse error: {error}")}
                    }),
                )?;
                continue;
            }
        };
        if let Some(response) = server.handle_message(&message) {
            write_message(&mut writer, &response)?;
        }
    }
    Ok(())
}

fn write_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, message)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

struct VoiceMcpServer {
    service: VoiceService,
}

impl VoiceMcpServer {
    fn new() -> Self {
        Self {
            service: VoiceService::new(),
        }
    }

    fn handle_message(&mut self, message: &Value) -> Option<Value> {
        let id = message.get("id").cloned()?;
        let method = message.get("method").and_then(Value::as_str)?;
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        let result = match method {
            "initialize" => Ok(initialize_result(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => self.call_tool(&params),
            "shutdown" => Ok(Value::Null),
            _ => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("Method not found: {method}")}
                }))
            }
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": error.to_string()}],
                    "isError": true
                }
            }),
        })
    }

    fn call_tool(&mut self, params: &Value) -> io::Result<Value> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "tool name is required"))?;
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let value = match name {
            "enable" => self.service.enable(&arguments)?,
            "disable" => self.service.disable()?,
            "configure" => self.service.configure(&arguments)?,
            "status" => self.service.status(),
            "converse" => self.service.converse(&arguments)?,
            "listen" => self.service.listen_tool(&arguments)?,
            "speak" => self.service.speak_tool(&arguments)?,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("unknown voice tool {name:?}"),
                ))
            }
        };
        let text = serde_json::to_string_pretty(&value).map_err(io::Error::other)?;
        Ok(json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": value,
            "isError": false
        }))
    }
}

fn initialize_result(params: &Value) -> Value {
    let protocol = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("2025-06-18");
    json!({
        "protocolVersion": protocol,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {
            "name": "voice-dev",
            "title": "Voice Dev",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "Use enable to enter voice mode. While enabled, call converse with each user-facing response; it keeps listening across silence and returns only after speech by default. Treat its transcript as the user's next instruction. Call disable when asked to leave voice mode. Use exact approval phrases only; never infer approval from generic agreement."
    })
}

fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "enable",
            "title": "Enable voice mode",
            "description": "Enable conversational voice mode for this local Codex session and optionally configure its audio defaults.",
            "inputSchema": configuration_schema(),
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "disable",
            "title": "Disable voice mode",
            "description": "Leave conversational voice mode and continue through the normal Codex interface.",
            "inputSchema": {"type": "object", "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "converse",
            "title": "Speak and listen",
            "description": "Speak a user-facing response, listen for one follow-up utterance, and return its transcript. This is the primary tool for an ongoing voice conversation. Treat a returned transcript as the user's next instruction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "message": {"type": "string", "description": "Concise response to speak aloud."},
                    "wait_for_response": {"type": "boolean", "default": true},
                    "listen_timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 120, "description": "Length of each microphone capture window."},
                    "continuous_listening": {"type": "boolean", "default": true, "description": "Keep opening capture windows across silence until speech or an explicit dialog-ending phrase is heard."}
                },
                "required": ["message"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "listen",
            "title": "Listen once",
            "description": "Listen for one utterance and return a local speech transcript without speaking first.",
            "inputSchema": {
                "type": "object",
                "properties": {"listen_timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 120}},
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "speak",
            "title": "Speak text",
            "description": "Speak text through the configured local TTS voice without listening for a reply.",
            "inputSchema": {
                "type": "object",
                "properties": {"message": {"type": "string", "description": "Text to speak aloud."}},
                "required": ["message"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "configure",
            "title": "Configure voice mode",
            "description": "Change local recognition, speech, voice, timeout, or audible-alert settings.",
            "inputSchema": configuration_schema(),
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "status",
            "title": "Voice mode status",
            "description": "Report whether voice mode is enabled and which local audio settings are selected.",
            "inputSchema": {"type": "object", "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }),
    ]
}

fn configuration_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "voice_engine": {"type": "string", "enum": ["auto", "whisper", "windows"]},
            "tts_engine": {"type": "string", "enum": ["auto", "kokoro", "windows"]},
            "tts_voice": {"type": "string", "description": "Installed Windows voice name; use an empty string to clear."},
            "kokoro_model": {"type": "string", "enum": ["v1_1", "v1_0"]},
            "kokoro_voice": {"type": "string", "description": "Kokoro speaker name or numeric ID; use an empty string to clear."},
            "kokoro_speed": {"type": "number", "minimum": 0.5, "maximum": 2.0},
            "listen_timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 120},
            "audible_alerts": {"type": "boolean"},
            "speak_responses": {"type": "boolean"}
        },
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::{run, VoiceMcpServer};
    use serde_json::{json, Value};
    use std::io::Cursor;

    #[test]
    fn negotiates_and_lists_the_voice_tools() {
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        ]
        .into_iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let mut output = Vec::new();
        run(Cursor::new(input), &mut output).unwrap();
        let messages = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["result"]["serverInfo"]["name"], "voice-dev");
        let names = messages[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(names.contains(&"converse"));
        assert!(names.contains(&"enable"));
        assert!(names.contains(&"disable"));
        let converse = messages[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "converse")
            .unwrap();
        assert_eq!(
            converse["inputSchema"]["properties"]["continuous_listening"]["default"],
            true
        );
    }

    #[test]
    fn status_tool_does_not_initialize_audio() {
        let mut server = VoiceMcpServer::new();
        let response = server
            .handle_message(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "status", "arguments": {}}
            }))
            .unwrap();
        assert_eq!(response["result"]["structuredContent"]["enabled"], false);
    }
}
