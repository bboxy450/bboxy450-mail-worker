// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
import { DurableObject } from "cloudflare:workers";
import { initSync } from "../pkg/mail.js";
import { summary, validSender } from "./mail-servitor.js";
import { api, initializeApi, appendEvent } from "./api.js";
import { accepts } from "./recipient.js";
import binary from "../pkg/mail_bg.wasm";
initSync({ module: binary });

const maxMail = 8 * 1024 * 1024;
const chunkSize = 512 * 1024;
const box = (env) => env.MAILBOX.getByName(env.MAIL_ADDRESS.toLowerCase());

export default {
  async email(message, env) {
    if (!accepts(env, message.to)) {
      message.setReject("Unknown recipient");
      return;
    }
    if (message.rawSize > maxMail) {
      message.setReject("Mailbox accepts messages up to 8 MiB");
      return;
    }
    await box(env).deliver(await new Response(message.raw).arrayBuffer());
  },
  fetch(request, env) {
    if (!new URL(request.url).pathname.startsWith("/v1/"))
      return new Response(null, { status: 404 });
    return box(env).fetch(request);
  },
};

export class Mailbox extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;

    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS mail(uid INTEGER PRIMARY KEY AUTOINCREMENT, digest BLOB NOT NULL UNIQUE, received TEXT NOT NULL, size INTEGER NOT NULL, flags INTEGER NOT NULL DEFAULT 0)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS part(uid INTEGER, n INTEGER, data BLOB NOT NULL, PRIMARY KEY(uid,n))",
    );
    this.sql.exec("CREATE TABLE IF NOT EXISTS identity(validity INTEGER)");
    this.sql.exec(
      "INSERT INTO identity SELECT unixepoch() WHERE NOT EXISTS(SELECT 1 FROM identity)",
    );
    ctx.storage.transactionSync(() => {
      initializeApi(this.sql);
      if (
        !this.sql.exec("SELECT 1 FROM policy WHERE key='imported-v1'").toArray()
          .length
      ) {
        this.sql.exec(
          "INSERT INTO change(kind,actor,uid,detail) SELECT 'received','migration',uid,'{}' FROM mail WHERE flags>=0 ORDER BY uid",
        );
        this.sql.exec("INSERT INTO policy VALUES('imported-v1')");
      }
    });
  }

  async deliver(bytes) {
    if (bytes.byteLength > maxMail) throw new Error("Message size limit");
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    this.ctx.storage.transactionSync(() => {
      if (
        this.sql.exec("SELECT 1 FROM mail WHERE digest=?", digest).toArray()
          .length
      )
        return;
      const date = new Date()
        .toUTCString()
        .slice(5, 25)
        .replace(/^(\d+) (\w+) /, "$1-$2-");
      const { uid } = this.sql
        .exec(
          "INSERT INTO mail(digest,received,size) VALUES(?,?,?) RETURNING uid",
          digest,
          date + " +0000",
          bytes.byteLength,
        )
        .one();
      const metadata = summary(new Uint8Array(bytes));
      this.sql.exec(
        "INSERT INTO headers(uid,subject,sender,message_id) VALUES(?,?,?,?)",
        uid,
        metadata.subject,
        metadata.from,
        metadata.message_id,
      );
      appendEvent(this.sql, "received", "email-routing", uid, {
        subject: metadata.subject,
      });
      for (let p = 0; p < bytes.byteLength; p += chunkSize) {
        this.sql.exec(
          "INSERT INTO part VALUES(?,?,?)",
          uid,
          p,
          bytes.slice(p, p + chunkSize),
        );
      }
    });
  }

  // Pre-HTTPS mailboxes have raw bytes but lack the header index.
  indexLegacy(row) {
    if (row.subject !== null) return row;
    const part = this.sql
      .exec(
        "SELECT substr(data,1,65536) AS header FROM part WHERE uid=? AND n=0",
        row.uid,
      )
      .toArray()[0];
    const h = summary(new Uint8Array(part?.header ?? 0));
    this.sql.exec(
      "INSERT OR IGNORE INTO headers VALUES(?,?,?,?)",
      row.uid,
      h.subject,
      h.from,
      h.message_id,
    );
    return { ...row, subject: h.subject, sender: h.from };
  }

  ids() {
    return Uint32Array.from(
      this.sql
        .exec("SELECT uid FROM mail WHERE flags>=0 ORDER BY uid")
        .toArray(),
      (r) => r.uid,
    );
  }
  validity() {
    return this.sql.exec("SELECT validity FROM identity").one().validity;
  }
  nextUid() {
    return this.sql
      .exec(
        "SELECT coalesce(max(seq),0)+1 AS n FROM sqlite_sequence WHERE name='mail'",
      )
      .one().n;
  }
  flags(uid) {
    return this.sql.exec("SELECT flags FROM mail WHERE uid=?", uid).one().flags;
  }
  setFlags(uid, flags) {
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("UPDATE mail SET flags=? WHERE uid=?", flags, uid);
      appendEvent(this.sql, "flags", this.imapActor, uid, { flags });
    });
  }
  expunge() {
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(
        "DELETE FROM part WHERE uid IN (SELECT uid FROM mail WHERE flags>=0 AND (flags & 16)!=0)",
      );
      this.sql.exec(
        "INSERT INTO change(kind,actor,uid,detail) SELECT 'expunged',?,uid,'{}' FROM mail WHERE flags>=0 AND (flags & 16)!=0",
        this.imapActor,
      );
      this.sql.exec(
        "DELETE FROM headers WHERE uid IN (SELECT uid FROM mail WHERE flags>=0 AND (flags & 16)!=0)",
      );
      // Keep only the digest and UID as a retry tombstone after releasing content.
      this.sql.exec(
        "UPDATE mail SET flags=-1, size=0, received='' WHERE flags>=0 AND (flags & 16)!=0",
      );
    });
  }
  received(uid) {
    return this.sql.exec("SELECT received FROM mail WHERE uid=?", uid).one()
      .received;
  }
  size(uid) {
    return this.sql.exec("SELECT size FROM mail WHERE uid=?", uid).one().size;
  }
  raw(uid) {
    const raw = new Uint8Array(this.size(uid));
    for (const { n, data } of this.sql.exec(
      "SELECT n,data FROM part WHERE uid=? ORDER BY n",
      uid,
    ))
      raw.set(new Uint8Array(data), n);
    return raw;
  }

  validSender(raw) {
    return validSender(raw, this.env.MAIL_ADDRESS);
  }
  fetch(request) {
    return api(this, request);
  }
}
