# Verification

The one Cargo package, bboxy450-mail-worker, builds the MIME Servitor, IMAP Wasm, Rust SDK and native CLI. The inventory in check.py fails if the workspace gains an unmapped package.

| Yarn model | State and owner | Real boundary |
| --- | --- | --- |
| MailboxDelivery | One digest, visible body, expunge tombstone and duplicate flag. SQLite owns the atomic delivery. | Worker email handler, duplicate replay, exact chunked bytes and local runtime restart |
| SubmitOnce | One outgoing identity, claim, provider acceptance and duplicate flag. The object commits its claim before calling the provider. | Draft revision conflict, duplicate SMTP submission, simulated provider rejection and replay of unknown state |
| RelayCursor | One inbox item, triage decision, stored receipt and cursor. The receptionist advances after recording the receipt. | Installed wake helper, interrupted internal handoff with an idempotent bus fixture, safe replay and visible activity |

Each model starts empty. Retry and restart can occur in any order. Safety holds without a fairness assumption. Progress assumes the consumer runs again and its dependencies return. An unknown external send can stay unresolved indefinitely. Each deliberately broken control removes its corresponding guard. Java TLC 1.7.4 and Yarn's native checker must agree on the complete labeled state graphs and safety/deadlock verdicts. For RelayCursor, weak fairness of storing the handoff and checkpointing the receipt gives eventual progress after triage. StalledCursor refutes this liveness property when checkpointing can only stutter. target/formal retains both backends' evidence and hashes of the inputs.

make verify builds the real Worker and Rust binary and runs them on loopback with ephemeral credentials. The process test also checks revoked roles, domain From validation, human takeover, MIME retrieval, mailbox settings installation and the pane. The MIME Servitor accepts one bounded job per frame and has no durable state. The Wrangler test delivers binary MIME across multiple 64 KiB port messages and checks sender rejections through SMTP. Cloudflare outbound traffic is captured by local Wrangler. The signed host envelope shape is used by the internal relay fixture. Live Cloudflare DNS, provider delivery, host wake scheduling and human inbox receipt require an installed deployment. The finite models abstract authentication, MIME, time, SQL implementation details and networks.
