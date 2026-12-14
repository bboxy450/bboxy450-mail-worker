# bboxy450-mail-worker

A Cloudflare mailbox for a bboxy swarm and its operator. A **Receptionist** seat watches incoming mail, files routine correspondence, relays actionable summaries to selected agents, and drafts replies. Open **mail** in the bboxy-term launcher to see the inbox and its history, edit a draft, send it from your domain, or take over a thread. Desktop mail apps can use the included loopback IMAP/SMTP bridge.

```mermaid
flowchart LR
    In[Incoming email] -->|Email Routing| Worker
    Worker <--> Box[Mailbox Durable Object and SQLite]
    Worker -->|Email Sending| Recipient
    SDK[Rust HTTPS client] <-->|443| Worker
    Pane[bboxy-term Mail pane] --> SDK
    Seat[Receptionist] --> SDK
    Seat -->|Signed internal summary| Agents[Selected swarm destinations]
    Desktop[Desktop mail app] --> Bridge[Local IMAP and SMTP]
    Bridge --> SDK
```

One address maps to one Durable Object. There is no public mail-server port, webmail frontend, Spectrum subscription or server TLS certificate to manage. HTTPS returns JSON metadata and raw MIME bytes. The Worker runs a Rust MIME Servitor for incoming headers and outgoing sender validation. The existing Rust IMAP compatibility endpoint keeps its own bindings. The native client, pane and bridge are Rust.

## Install the desktop client

Singularity bundles `bboxy-mail` inside the app, so its mail tools work once a mailbox is connected (next section). Elsewhere, install the client first: the `mail_*` tools and the Mail pane call it and fail until it is present.

On Apple Silicon, use the v0.2.1 signed installer. It downloads the binary, checks its SHA-256 against the digest pinned in the released `install.py`, and installs it under `~/.local/bin`. Only Python 3 is required. When GnuPG is present it also verifies the pinned publisher signature; `--with-term` requires GnuPG. The installer and its detached signature are release assets. The publisher fingerprint is `9B07E849480C68328CA20684844ECC0587DE7AB0`. [Signed release](https://github.com/bboxy450/bboxy450-mail-worker/releases/tag/v0.2.1)

```sh
curl -fsSLO https://github.com/bboxy450/bboxy450-mail-worker/releases/download/v0.2.1/install.py
python3 install.py
```

From a trusted checkout the same script verifies with GnuPG:

```sh
python3 scripts/install.py --plan --with-term
python3 scripts/install.py --with-term
```

An existing bboxy-term app is reused. On a fresh Mac, `--with-term` verifies a pinned upstream commit and invokes its local ad-hoc app build. That source build requires the upstream build dependencies and disk space. Omit the flag for the CLI and bridge alone. Other Rust desktop hosts can build the client with `cargo install --locked --path .`. The Receptionist runner currently targets Unix. [bboxy-term build requirements](https://github.com/bboxy450/bboxy450-term)

## Connect an existing mailbox

An owner or paired device supplies the Worker origin and the appropriate credential. Setup reads the credential from stdin, verifies the pairing and writes a private, atomic profile. The commands below assume `~/.local/bin` is on PATH.

```sh
bboxy-mail setup --url https://YOUR-WORKER.workers.dev < mailbox-token
bboxy-mail info --json
bboxy-mail inbox
```

### Add a receptionist and the Mail pane

From the owner's paired profile, run this once per swarm. Substitute a real destination the seat is authorized to write.

```sh
bboxy-mail install-swarm /path/to/swarm --actor frontdesk --destination channels/office
```

This provisions a dedicated receptionist credential, installs the workspace job, and registers **receptionist** as a worker-class role and **mail** as a bboxy-term launcher entry. Repeating setup reuses the same credential. An owner can also give someone a separately provisioned receptionist token to run setup. The Mail launcher reads the user's default profile. For another mailbox use `BBOXY_MAIL_CONFIG` or `bboxy-mail --config PATH pane`.

To add only the **Mail** launcher, without a swarm or receptionist:

```sh
bboxy-mail install-launcher
```

Launch a bboxy450-harness Codex seat with the **receptionist** role in this swarm. Its Oracle can use this standing brief:

> Monitor this workspace using the installed mail-receptionist skill. Classify incoming correspondence as file, review or relay. Relay only the relevant summary to an allowed internal destination. Draft a reply when useful. Keep the watcher armed until the monitoring assignment ends.

The job waits in the authenticated seat's background Python execution. The client checks for arrivals every 45 seconds by default. A new arrival wakes the seat through the harness completion mechanism. The seat records a decision before its handoff and advances its cursor after the host confirms storage. A lost response reuses the original operation ID on the same seat. Storage confirms an internal message was stored. Delivery and action are separate host evidence. Reopen the workspace or restart bboxy-term to load newly installed launcher settings if needed.

**See and control the work.** Launch **mail** or run `bboxy-mail pane`. Select a UID to read the message and see its actors, decisions and receipts. Open `draft ID`, use `edit replacement text`, then `send` to submit that revision. `hold` and `release` control the selected message. `pause` and `resume` control mailbox automation. `pane --once` prints a snapshot. The CLI exposes the same operations for agents:

```sh
bboxy-mail changes 0 --json
bboxy-mail read 7 --json
bboxy-mail triage 7 relay --note 'Customer asked to reschedule Tuesday' --destination channels/office
printf '%s\n' 'Would Wednesday work?' | bboxy-mail draft reply-7 customer@example.org 'Re: Tuesday' --uid 7
bboxy-mail show-draft reply-7
bboxy-mail send reply-7 1
```

The final command requires send authority. A receptionist can read, triage and draft. A reader can inspect. A client can use the bridge and submit its own drafts. Owners pair or revoke credentials, edit others' drafts and control automation. The service derives audit actors from authenticated credentials. For mutually untrusted processes, isolate their OS identities and profile directories. A bearer credential is usable by any process that can read it.

### Use an ordinary desktop mail app

Pair a **client** credential on the desktop and run `bboxy-mail bridge`. The owner can issue it with `bboxy-mail grant desktop client --json`. The token appears once in that response. Keep the bridge running while the app syncs.

| Mail client setting | Incoming | Outgoing |
| --- | --- | --- |
| Protocol | IMAP | SMTP |
| Host | 127.0.0.1 | 127.0.0.1 |
| Port | 1143 | 1025 |
| Connection security | Plain loopback | Plain loopback |
| Username | Full domain address | Full domain address |
| Password | Paired mailbox token | Same token |

The remote hop uses HTTPS. The bridge binds only to loopback and verifies the mailbox login. Use local Sent and Drafts folders. There is one server-side INBOX, an 8 MiB inbound limit, basic SEARCH, UID or sequence FETCH, flags and expunge. The bridge supports a subset of IMAP4rev1. SMTP accepts one envelope recipient and up to 950,000 MIME bytes per submission. The cloud enforces the configured From identity. A stock mobile mail app cannot reach a bridge running on a different device.

## Deploy a mailbox on your domain

Workers Paid starts at **$5 per account per month** and is required to send to arbitrary recipients. Email Sending includes 3,000 sends per month on Paid. Storage and usage can incur additional charges. Cloudflare describes Email Sending as transactional. [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/) · [Email pricing](https://developers.cloudflare.com/email-service/platform/pricing/)

1. Enable Cloudflare Email Routing for the domain and onboard it for Email Sending. Verify DNS and signing records. Plan any MX cutover separately if another service already receives your mail. [Routing setup](https://developers.cloudflare.com/email-routing/get-started/enable-email-routing/) · [Sending setup](https://developers.cloudflare.com/email-service/get-started/send-emails/)
2. Install the build prerequisites below. Give the provisioning process a scoped `CLOUDFLARE_API_TOKEN` for the intended account and zone. It needs to read the zone, Workers subdomain and routing settings, deploy the Worker with Durable Objects and create one exact-address routing rule.
3. Inspect the machine-readable plan, then repeat with `--apply` for a live deployment.

   ```sh
   python3 scripts/onboard.py --account ACCOUNT_ID --zone ZONE_ID --address you@example.com
   ```

Add `--from-name "Full Name"` to set the display name on sent drafts, and repeat it on every redeploy. The SMTP bridge keeps the client's own From name.

The script creates a private owner profile, deploys the HTTPS Worker, validates its address and authenticated identity, and connects the exact address to it. With `--catch-all` every address on the domain is an alias of that mailbox: the Worker accepts them (`MAIL_CATCH_ALL`), and the zone's catch-all rule is pointed at it. The output's `replaced_catch_all` is the rule it replaced; keep it, it is the rollback. Its rerun reuses that profile. An existing conflicting route requires an explicit cutover. The script never upgrades a subscription. If you operate a previous release, retain its Worker name, Durable Object namespace and address when redeploying; configure MAIL_OWNER_TOKEN for the new API and pair clients with the bridge. A new Worker name creates a separate mailbox.

## MIME Servitor

`pkg/mail_servitor.wasm` reads MIME jobs on `jobs` and returns summaries or sender
verdicts on `results`. Each frame handles one complete message and retains no
mail or state. The Cloudflare host supplies Email Routing, SQLite, and Email
Sending. Watch the inbox headers and sender-validation responses through the
existing API. Remove or roll back the Worker version to dismiss the cartridge.

A job starts with ASCII `S` for a summary, or `V` followed by the UTF-8
allowed sender. Stream MIME as chunks up to 64 KiB, with at most 8 MiB total,
and terminate with an empty message. The result is UTF-8 JSON for `S`, or one
byte (0 or 1) for `V`.

## State and recovery

The Durable Object writes original MIME bytes, digest, UID and incoming change together. Repeated identical mail is stored once. Expunge removes body chunks and indexed headers and retains an audit entry and digest tombstone. Audit metadata can retain the subject. Reconnecting clients use a cursor to catch up. Draft revisions reject stale edits. Outbound submission claims are durable before calling the provider. An interrupted submission remains **unknown** and automatic retries cannot send it twice. Inspect provider logs before making a fresh submission. A successful submission means the provider accepted the request.

## Build and verify

Use Rust, the wasm32-unknown-unknown target, wasm-bindgen-cli 0.2.130, Node 22+, npm, Python 3.11+, Java 17+ and curl.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
npm ci
make verify
```

The gate drives a real local Worker, temporary SQLite storage, the native CLI, Python IMAP/SMTP clients, the installed Receptionist helper and the pane. It exercises replay, human takeover, revocation, restarts and ambiguous sends without a Cloudflare account. The swarm bus and provisioning account are disposable test doubles. Models, bounds, broken controls and remaining live coverage are in [verification](verification/README.md).
