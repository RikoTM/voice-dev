# voice-dev

`voice-dev` is a conversational companion for coding harnesses. The first target is Codex, but its core types intentionally do not mention Codex, microphones, or terminals.

The current milestone is a terminal-driven end-to-end prototype. It opens a Codex App Server thread, streams the reply, alerts when Codex finishes or needs attention, and safely relays approval decisions. This exercises the same boundary that local voice and remote clients will use next.

## Run

Prerequisites:

- Rust 1.87 or newer
- An installed and authenticated `codex` CLI
- Optional: `spd-say` on Linux, `say` on macOS, or System.Speech on Windows

```sh
cargo run -- --cwd /path/to/project
```

Add `--speak` for operating-system text-to-speech. The terminal bell is always used as the basic audio alert. Use `--read-only` to prevent workspace edits. Enter `/quit` to exit.

## Architecture

```text
                       +----------------------+
local voice ---------->|                      |----------> Codex App Server
terminal (today) ----->| conversation control|            Claude adapter (later)
remote client (later)->|                      |
                       +----------------------+
```

- `Harness` translates a provider protocol into provider-neutral events.
- `InteractionPort` supplies user instructions, attention responses, and notifications.
- `Controller` owns the conversation without knowing whether either side is local or remote.
- `CodexHarness` is the first provider adapter and communicates over JSON-RPC/JSONL.

See [docs/roadmap.md](docs/roadmap.md) for the voice, Claude, and remote phases.

## Safety defaults

- Codex runs in `workspace-write` with `on-request` approvals by default.
- Approval requests are rendered separately from conversational questions.
- The terminal adapter distinguishes one-time, session, deny, and cancel decisions.
- Future voice approval will accept an exact phrase such as “approve once,” never a generic “yes.”
- A future remote relay will not expose Codex App Server directly to the internet.

