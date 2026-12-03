# bboxy450-mail-worker

A personal domain inbox on Cloudflare. One address maps to one SQLite-backed Durable Object. A small JavaScript adapter connects Email Routing and inbound TCP to the Rust IMAP and TLS implementation. Open the mailbox in an IMAP client and send replies using Cloudflare's SMTP service.

**Check the price before switching mail providers.** A public IMAP port needs a Spectrum Worker origin on a Pro or Business zone, or Spectrum Enterprise. Pro starts at $20/month billed annually or $25 month-to-month. Sending to arbitrary recipients also requires Workers Paid. A single mailbox on a new paid zone can therefore cost more than hosted mail. [Spectrum plans](https://developers.cloudflare.com/spectrum/protocols-per-plan/) · [Zone pricing](https://www.cloudflare.com/plans/) · [Email Sending pricing](https://developers.cloudflare.com/email-service/platform/pricing/)

```mermaid
flowchart LR
    Sender -->|mail for your address| Routing[Cloudflare Email Routing]
    Routing --> Worker
    Client[Mail client] <-->|IMAPS port 993| Spectrum
    Spectrum <-->|encrypted TCP| Worker
    Worker <--> Box[Mailbox Durable Object with SQLite and Rust TLS]
    Client -->|SMTP submission port 465| SMTP[Cloudflare Email Sending]
    SMTP -->|From your domain| Recipient
```

## Run the checks locally

Install Rust, Node 22 or newer, npm, Python 3, Java 17 or newer, curl, OpenSSL and LLVM with a WebAssembly-capable clang and llvm-ar. On Apple Silicon the Makefile recognizes Homebrew LLVM. Elsewhere set `CC_wasm32_unknown_unknown` and `AR_wasm32_unknown_unknown` if the default tools cannot build ring for Wasm.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
npm ci
make verify
```

The test boots the pinned Wrangler locally with a temporary certificate, password and storage directory. Python's IMAP client checks the peer certificate, logs in, reads a binary message delivered by the local Email Routing handler, and reconnects after a restart. The formal gate downloads checksum-pinned TLC on its first run. Neither test uses a Cloudflare account.

## Connect a domain

1. Set `MAIL_ADDRESS` in `wrangler.toml` to the one address you want to receive. The lowercase address names its Durable Object. Changing it selects a different mailbox.
2. Obtain a publicly trusted certificate for the IMAP hostname, such as `imap.example.com`. Store the full PEM chain as the `TLS_CERT` Worker secret and its matching private key as `TLS_KEY`. Use a separate high-entropy password for the `IMAP_PASSWORD` secret. Renew the certificate and update these secrets before expiry. Clients validate this certificate directly.
3. With the intended Cloudflare account selected, deploy and set the secrets. The following commands expect paths to your own certificate files and prompt for the IMAP password.

   ```sh
   npx wrangler deploy
   npx wrangler secret put TLS_CERT < fullchain.pem
   npx wrangler secret put TLS_KEY < privkey.pem
   npx wrangler secret put IMAP_PASSWORD
   ```

4. Create a Spectrum TCP application on the IMAP hostname and port **993**, with this Worker as origin. Use TLS passthrough. Rustls terminates TLS in the mailbox. The `8993` listener in the Wrangler config is for local development. [Worker-origin setup](https://developers.cloudflare.com/spectrum/how-to/route-tcp-traffic-to-a-worker/)
5. Enable Email Routing on the receiving domain and route the exact address to the Worker. Plan the MX cutover if the domain already receives mail elsewhere. [Email Routing setup](https://developers.cloudflare.com/email-routing/get-started/enable-email-routing/)
6. Onboard the sending domain in Cloudflare Email Sending, verify the signing DNS records, and create an Email Sending: Edit token for SMTP. Cloudflare documents this service as transactional email. The token can send from any onboarded domain in its account. [Domain setup](https://developers.cloudflare.com/email-service/get-started/send-emails/) · [SMTP submission](https://developers.cloudflare.com/email-service/api/send-emails/smtp/)

| Client setting | Receive | Send |
| --- | --- | --- |
| Protocol | IMAP with implicit TLS | SMTP with implicit TLS |
| Server | Your Spectrum IMAP hostname | smtp.mx.cloudflare.net |
| Port | 993 | 465 |
| Username | Full mailbox address | api_token |
| Password | IMAP_PASSWORD | Email Sending token |

Set the account's From and reply address to your domain mailbox. Configure Sent and Drafts as local folders. Cloudflare SMTP accepts the outgoing message separately from the Worker.

## Mailbox behavior

The server exposes one INBOX. It supports LOGIN over TLS, LIST/LSUB, STATUS, SELECT/EXAMINE, basic SEARCH, FETCH with UID or sequence numbers, read/unread and other standard flags, STORE, EXPUNGE, CLOSE, NOOP and LOGOUT. Clients can poll with NOOP. The first release implements a subset of IMAP4rev1. Server-side folders, APPEND, IDLE, full-text search and general nested message/rfc822 traversal are outside its scope. Graphical client compatibility varies.

Email Routing stores the original MIME bytes, up to 8 MiB per message. A SQLite transaction assigns an increasing UID and writes chunks small enough for SQLite rows. Repeating identical bytes for the same mailbox produces one message, including after expunge. Expunge frees the body and retains the UID and digest. A client whose sequence numbers became stale can issue NOOP or reselect. IMAP command lines are limited to 8 KiB. Large FETCH requests may need smaller batches.

The project publishes source and an autonomous local acceptance test. Production DNS, certificate renewal, external SMTP delivery and client-specific behavior belong to the configured domain.
