// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
import { EmailMessage } from "cloudflare:email";
import { Session } from "../pkg/mail.js";

const encoder = new TextEncoder();
const keyPattern = /^[a-zA-Z0-9_-]{1,96}$/;
const addressPattern = /^[^\s<>@,;:]+@[^\s<>@,;:]+\.[^\s<>@,;:]+$/;
const json = (value, status = 200) =>
  Response.json(value, { status, headers: { "Cache-Control": "no-store" } });
const fail = (status, message) => {
  throw new ApiError(message, { cause: status });
};
class ApiError extends Error {}
const check = (ok, reason = "invalid input") => {
  if (!ok) fail(400, reason);
};
const row = (sql, query, ...args) => sql.exec(query, ...args).toArray()[0];
const hash = async (value) =>
  [
    ...new Uint8Array(
      await crypto.subtle.digest("SHA-256", encoder.encode(value)),
    ),
  ]
    .map((n) => n.toString(16).padStart(2, "0"))
    .join("");
const token = () => crypto.randomUUID() + crypto.randomUUID();
// MAIL_FROM_NAME, when set, is the display name on every draft this mailbox sends.
const sender = (env) =>
  env.MAIL_FROM_NAME
    ? { email: env.MAIL_ADDRESS, name: env.MAIL_FROM_NAME }
    : env.MAIL_ADDRESS;

export function initializeApi(sql) {
  for (const statement of [
    "CREATE TABLE IF NOT EXISTS headers(uid INTEGER PRIMARY KEY, subject TEXT, sender TEXT, message_id TEXT)",
    "CREATE TABLE IF NOT EXISTS change(seq INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT DEFAULT CURRENT_TIMESTAMP, kind TEXT, actor TEXT, uid INTEGER, detail TEXT)",
    "CREATE TABLE IF NOT EXISTS grant_key(id TEXT PRIMARY KEY, digest TEXT UNIQUE, role TEXT)",
    "CREATE TABLE IF NOT EXISTS policy(key TEXT PRIMARY KEY)",
    "CREATE TABLE IF NOT EXISTS draft(id TEXT PRIMARY KEY, uid INTEGER, actor TEXT, revision INTEGER, content TEXT, state TEXT, receipt TEXT)",
    "CREATE TABLE IF NOT EXISTS decision(uid INTEGER PRIMARY KEY, actor TEXT, category TEXT, note TEXT, destination TEXT)",
    "CREATE TABLE IF NOT EXISTS relay(uid INTEGER PRIMARY KEY, receipt TEXT)",
    "CREATE TABLE IF NOT EXISTS imap_session(id TEXT PRIMARY KEY, credential TEXT, expires INTEGER, state TEXT)",
  ])
    sql.exec(statement);
}
export function appendEvent(sql, kind, actor, uid, detail = {}) {
  sql.exec(
    "INSERT INTO change(kind,actor,uid,detail) VALUES(?,?,?,?)",
    kind,
    actor,
    uid,
    JSON.stringify(detail),
  );
}
async function body(request) {
  if (!request.body) return {};
  const reader = request.body.getReader();
  const parts = [];
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    length += value.length;
    if (length > 1400000) {
      await reader.cancel();
      fail(413, "request too large");
    }
    parts.push(value);
  }
  try {
    return JSON.parse(await new Blob(parts).text());
  } catch {
    fail(400, "invalid JSON");
  }
}
async function dispatch(box, request) {
  const { sql, env } = box;
  const bearer = request.headers
    .get("Authorization")
    ?.match(/^Bearer ([\w.-]{24,256})$/)?.[1];
  if (!bearer) fail(401, "mailbox credential required");
  const digest = await hash(bearer);
  const owner =
    env.MAIL_OWNER_TOKEN &&
    crypto.subtle.timingSafeEqual(
      encoder.encode(digest),
      encoder.encode(await hash(env.MAIL_OWNER_TOKEN)),
    );
  const url = new URL(request.url);
  const path = url.pathname.slice(4).split("/");
  const [route, id, sub] = path;
  const method = request.method;
  // Recheck revocation and mailbox policy after reading a potentially slow HTTP body.
  const input = method === "POST" ? await body(request) : {};
  check(input !== null && typeof input === "object" && !Array.isArray(input));
  const actor = owner
    ? { id: "owner", role: "owner" }
    : row(sql, "SELECT id,role FROM grant_key WHERE digest=?", digest);
  if (!actor) fail(401, "credential revoked or invalid");
  const allow = (...roles) => {
    if (!owner && !roles.includes(actor.role))
      fail(403, "role lacks this permission");
  };
  const lock = (key) => !!row(sql, "SELECT 1 FROM policy WHERE key=?", key);
  const mutable = (uid) => {
    if (!owner && (lock("paused") || (uid && lock("hold:" + uid))))
      fail(409, "automation paused or thread under human control");
  };
  const event = (kind, uid, detail) =>
    appendEvent(sql, kind, actor.id, uid, detail);
  const num = (s) => {
    let n = Number(s);
    check(Number.isSafeInteger(n) && n >= 0);
    return n;
  };
  const message = (uid) => {
    if (!row(sql, "SELECT 1 FROM mail WHERE uid=? AND flags>=0", uid))
      fail(404, "message missing");
  };
  const transaction = (fn) => box.ctx.storage.transactionSync(fn);
  if (route === "info" && method === "GET")
    return json({
      address: env.MAIL_ADDRESS,
      actor: actor.id,
      role: actor.role,
      paused: lock("paused"),
    });
  if (route === "grants" && method === "POST") {
    allow();
    check(
      typeof input.actor === "string" &&
        keyPattern.test(input.actor) &&
        input.actor !== "owner" &&
        ["reader", "receptionist", "client"].includes(input.role),
    );
    const secret = input.token ?? token();
    check(typeof secret === "string" && /^[a-zA-Z0-9_-]{40,128}$/.test(secret));
    const fingerprint = await hash(secret);
    const existing = row(
      sql,
      "SELECT role,digest FROM grant_key WHERE id=?",
      input.actor,
    );
    if (existing) {
      if (existing.role === input.role && existing.digest === fingerprint)
        return json({ actor: input.actor, token: secret });
      fail(409, "actor already paired");
    }
    transaction(() => {
      sql.exec(
        "INSERT INTO grant_key VALUES(?,?,?)",
        input.actor,
        fingerprint,
        input.role,
      );
      event("paired", null, { actor: input.actor, role: input.role });
    });
    return json({ actor: input.actor, token: secret }, 201);
  }
  if (route === "grants" && id && method === "DELETE") {
    allow();
    transaction(() => {
      sql.exec("DELETE FROM grant_key WHERE id=?", id);
      event("revoked", null, { actor: id });
    });
    return json({ revoked: id });
  }
  if (route === "policy" && method === "POST") {
    allow();
    const uid = num(input.uid ?? 0);
    if (uid) message(uid);
    check(typeof input.paused === "boolean");
    const key = uid ? "hold:" + uid : "paused";
    transaction(() => {
      if (input.paused) sql.exec("INSERT OR IGNORE INTO policy VALUES(?)", key);
      else sql.exec("DELETE FROM policy WHERE key=?", key);
      event(input.paused ? "paused" : "resumed", uid || null, {});
    });
    return json({ uid, paused: input.paused });
  }
  if (route === "activity" && method === "GET")
    return json({
      items: sql
        .exec("SELECT * FROM change ORDER BY seq DESC LIMIT 100")
        .toArray()
        .map((r) => ({ ...r, detail: JSON.parse(r.detail) })),
    });
  if (route === "changes" && method === "GET") {
    const after = num(url.searchParams.get("after") ?? 0);
    const items = sql
      .exec(
        "SELECT c.*, (m.uid IS NOT NULL AND m.flags>=0) AS available, EXISTS(SELECT 1 FROM policy WHERE key='hold:'||c.uid) AS held, EXISTS(SELECT 1 FROM decision WHERE uid=c.uid) AS triaged FROM change c LEFT JOIN mail m ON m.uid=c.uid WHERE seq>? ORDER BY seq LIMIT 100",
        after,
      )
      .toArray()
      .map((r) => ({ ...r, detail: JSON.parse(r.detail) }));
    return json({ items, cursor: items.at(-1)?.seq ?? after });
  }
  if (route === "messages" && method === "GET") {
    if (id) {
      const uid = num(id);
      message(uid);
      if (sub === "raw")
        return new Response(box.raw(uid), {
          headers: {
            "Content-Type": "message/rfc822",
            "Cache-Control": "no-store",
          },
        });
      return json({
        uid,
        held: lock("hold:" + uid),
        decision: row(sql, "SELECT * FROM decision WHERE uid=?", uid) ?? null,
        events: sql
          .exec(
            "SELECT * FROM change WHERE uid=? ORDER BY seq DESC LIMIT 100",
            uid,
          )
          .toArray()
          .map((r) => ({ ...r, detail: JSON.parse(r.detail) })),
      });
    }
    return json({
      items: sql
        .exec(
          "SELECT m.uid,m.flags,m.size,h.subject,h.sender FROM mail m LEFT JOIN headers h ON h.uid=m.uid WHERE m.flags>=0 AND m.uid<? ORDER BY m.uid DESC LIMIT 100",
          num(url.searchParams.get("before") ?? 4294967296),
        )
        .toArray()
        .map((m) => box.indexLegacy(m)),
    });
  }
  if (route === "triage" && method === "POST") {
    allow("receptionist");
    const uid = num(input.uid);
    message(uid);
    mutable(uid);
    check(
      ["relay", "file", "review"].includes(input.category) &&
        typeof input.note === "string" &&
        input.note.length <= 2048,
    );
    const dest = input.destination ?? "";
    check(
      typeof dest === "string" &&
        dest.length <= 256 &&
        (input.category !== "relay" || dest.length > 0),
    );
    const existing = row(sql, "SELECT * FROM decision WHERE uid=?", uid);
    if (existing) {
      if (
        existing.category !== input.category ||
        existing.note !== input.note ||
        existing.destination !== dest
      )
        fail(409, "already triaged");
      return json(existing);
    }
    transaction(() => {
      sql.exec(
        "INSERT INTO decision VALUES(?,?,?,?,?)",
        uid,
        actor.id,
        input.category,
        input.note,
        dest,
      );
      event("triaged", uid, {
        category: input.category,
        note: input.note,
        destination: dest,
      });
    });
    return json({ uid, category: input.category, destination: dest });
  }
  if (route === "relay" && method === "POST") {
    allow("receptionist");
    const uid = num(input.uid);
    mutable(uid);
    const d = row(sql, "SELECT * FROM decision WHERE uid=?", uid);
    if (!d || d.category !== "relay") fail(409, "no relay requested");
    check(typeof input.receipt === "string" && keyPattern.test(input.receipt));
    const existing = row(sql, "SELECT receipt FROM relay WHERE uid=?", uid);
    if (existing && existing.receipt !== input.receipt)
      fail(409, "receipt mismatch");
    if (!existing)
      transaction(() => {
        sql.exec("INSERT INTO relay VALUES(?,?)", uid, input.receipt);
        event("relayed", uid, {
          receipt: input.receipt,
          destination: d.destination,
        });
      });
    return json({ uid, receipt: input.receipt });
  }
  if (route === "drafts" && id && keyPattern.test(id)) {
    const old = row(sql, "SELECT * FROM draft WHERE id=?", id);
    if (method === "GET") {
      if (!old) fail(404, "draft missing");
      return json({ ...old, content: JSON.parse(old.content) });
    }
    if (method === "POST" && !sub) {
      allow("receptionist", "client");
      const uid = num(input.uid ?? 0);
      if (uid) message(uid);
      mutable(uid);
      if (old) mutable(old.uid);
      check(
        addressPattern.test(input.to) &&
          typeof input.to === "string" &&
          input.to.length <= 254,
      );
      check(
        typeof input.subject === "string" &&
          input.subject.length <= 512 &&
          !/[\r\n]/.test(input.subject),
      );
      check(typeof input.text === "string" && input.text.length <= 200000);
      const content = JSON.stringify({
        to: input.to,
        subject: input.subject,
        text: input.text,
      });
      if (old && !owner && old.actor !== actor.id)
        fail(403, "draft belongs to another actor");
      if (old && old.uid === uid && old.content === content)
        return json({ id, revision: old.revision, state: old.state });
      if (
        old &&
        (old.state !== "draft" ||
          old.uid !== uid ||
          old.revision !== input.revision)
      )
        fail(409, "draft changed");
      const revision = (old?.revision ?? 0) + 1;
      transaction(() => {
        sql.exec(
          "INSERT INTO draft VALUES(?,?,?,?,?,'draft',NULL) ON CONFLICT(id) DO UPDATE SET content=excluded.content,revision=excluded.revision",
          id,
          uid,
          old?.actor ?? actor.id,
          revision,
          content,
        );
        event("drafted", uid || null, {
          id,
          revision,
          to: input.to,
          subject: input.subject,
        });
      });
      return json({ id, revision, state: "draft" });
    }
    if (method === "POST" && sub === "send") {
      allow("client");
      if (!old) fail(404, "draft missing");
      mutable(old.uid);
      if (!owner && old.actor !== actor.id)
        fail(403, "only owner can send another actor's draft");
      if (old.revision !== input.revision) fail(409, "draft changed");
      if (old.state !== "draft")
        return json(
          { id, state: old.state, receipt: old.receipt },
          old.state === "sent" ? 200 : 409,
        );
      const content = JSON.parse(old.content),
        original = old.uid
          ? row(sql, "SELECT message_id FROM headers WHERE uid=?", old.uid)
              ?.message_id
          : null;
      const headers =
        original && /^<[^<>\s]+>$/.test(original)
          ? { "In-Reply-To": original, References: original }
          : {};
      return sendOnce(box, id, actor.id, old.uid, () =>
        env.OUTBOUND.send({ from: sender(env), ...content, headers }),
      );
    }
  }
  if (route === "smtp" && method === "POST") {
    allow("client");
    mutable(0);
    check(
      typeof input.to === "string" &&
        addressPattern.test(input.to) &&
        typeof input.raw === "string",
    );
    let raw;
    try {
      raw = Uint8Array.from(atob(input.raw), (s) => s.charCodeAt(0));
    } catch {
      fail(400, "invalid MIME encoding");
    }
    const key = "smtp-" + (await hash(input.to + "\n" + input.raw));
    // Validate the sole From header with the Rust MIME parser before provider submission.
    if (!box.validSender(raw)) fail(400, "From must be the configured address");
    if (!owner && !row(sql, "SELECT 1 FROM grant_key WHERE digest=?", digest))
      fail(401, "revoked");
    mutable(0);
    const old = row(sql, "SELECT state,receipt FROM draft WHERE id=?", key);
    if (old) return json({ id: key, ...old }, old.state === "sent" ? 200 : 409);
    sql.exec(
      "INSERT INTO draft VALUES(?,0,?,1,?,'draft',NULL)",
      key,
      actor.id,
      JSON.stringify({ to: input.to }),
    );
    return sendOnce(box, key, actor.id, 0, () =>
      env.OUTBOUND.send(
        new EmailMessage(env.MAIL_ADDRESS, input.to, raw.buffer),
      ),
    );
  }
  if (route === "imap" && method === "POST") {
    allow("client");
    mutable(0);
    sql.exec("DELETE FROM imap_session WHERE expires<unixepoch()");
    if (!id) {
      if (
        row(
          sql,
          "SELECT count(*) AS n FROM imap_session WHERE credential=?",
          digest,
        ).n >= 32
      )
        fail(429, "too many IMAP sessions");
      const sid = crypto.randomUUID(),
        s = new Session();
      try {
        sql.exec(
          "INSERT INTO imap_session VALUES(?,?,unixepoch()+1800,?)",
          sid,
          digest,
          s.checkpoint(),
        );
      } finally {
        s.free();
      }
      return json({ session: sid });
    }
    const stored = row(
      sql,
      "SELECT state FROM imap_session WHERE id=? AND credential=?",
      id,
      digest,
    );
    if (!stored) fail(410, "IMAP session expired");
    if (sub === "close") {
      sql.exec("DELETE FROM imap_session WHERE id=?", id);
      return json({ closed: true });
    }
    check(
      typeof input.line === "string" &&
        input.line.length <= 8192 &&
        /^[^\r\n]*\r\n$/.test(input.line),
    );
    const s = Session.resume(stored.state);
    try {
      box.imapActor = actor.id; // synchronous Rust callbacks use the authenticated actor.
      const bytes = s.command(
        encoder.encode(input.line),
        box,
        env.MAIL_ADDRESS,
        bearer,
      );
      if (s.closed()) sql.exec("DELETE FROM imap_session WHERE id=?", id);
      else
        sql.exec(
          "UPDATE imap_session SET state=?,expires=unixepoch()+1800 WHERE id=?",
          s.checkpoint(),
          id,
        );
      return new Response(bytes, {
        headers: {
          "Content-Type": "application/octet-stream",
          "Cache-Control": "no-store",
          "X-Mail-Closed": String(s.closed()),
        },
      });
    } finally {
      s.free();
    }
  }
  fail(404, "unknown mailbox operation");
}
async function sendOnce(box, id, actor, uid, submit) {
  const { sql, ctx } = box;
  // Commit the claim before the provider can observe a byte. A crash leaves an explicit unknown.
  ctx.storage.transactionSync(() => {
    sql.exec("UPDATE draft SET state='unknown' WHERE id=?", id);
    appendEvent(sql, "submission-started", actor, uid || null, { id });
  });
  await ctx.storage.sync();
  let reply;
  try {
    reply = await submit();
  } catch {
    appendEvent(sql, "delivery-unknown", actor, uid || null, { id });
    return json({ id, state: "unknown" }, 409);
  }
  const receipt = reply?.messageId ?? null;
  ctx.storage.transactionSync(() => {
    sql.exec("UPDATE draft SET state='sent',receipt=? WHERE id=?", receipt, id);
    appendEvent(sql, "submitted", actor, uid || null, { id, receipt });
  });
  return json({ id, state: "sent", receipt });
}
export async function api(box, request) {
  try {
    return await dispatch(box, request);
  } catch (error) {
    if (error instanceof ApiError)
      return json({ error: error.message }, error.cause);
    throw error;
  }
}
