# Mailbox verification

| Crate | Model | Implementation witness |
| --- | --- | --- |
| bboxy450-mail-worker | MailboxDelivery in examples/model.rs | Mailbox.deliver and Mailbox.expunge in worker/index.js, exercised by tests/smoke.py through Email Routing and IMAPS |

One Durable Object owns one digest. An accepted delivery, wrong recipient, expunge or restart is one atomic step. The model starts empty, permits arbitrary retries and restarts, and checks that expunged mail stays absent and a digest never creates two copies. Delivery and expunge finish within their atomic step. No fairness assumption promises an upstream arrival. BrokenDelivery deliberately creates a duplicate on retry. make verify compares full reachable state and labeled transition sets plus verdicts between the Yarn native checker and pinned Java TLC. The local target/formal directory retains models, native graphs, Java graphs and verdict logs alongside source hashes.

Raw byte lengths, SHA-256 collisions, mailbox flags, SQL transaction semantics, UID allocation, TLS and the IMAP parser are outside the finite model. The process witness covers actual local runtime restart, encrypted and rejected login, exact MIME bytes across multiple chunks, stable UIDs, unseen/seen flags, a stale second session and expunge/replay. External DNS, billing, real inbound delivery and managed SMTP require an onboarded Cloudflare domain.
