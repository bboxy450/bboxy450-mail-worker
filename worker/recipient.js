// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
// Which recipients one mailbox answers for. By default its own address only.
// With MAIL_CATCH_ALL = "1" every address on its domain is an alias of it:
// the mail lands in the same mailbox and keeps the recipient it was sent to.
export function accepts(env, to) {
  const own = String(env.MAIL_ADDRESS).toLowerCase();
  const recipient = String(to).toLowerCase();
  if (recipient === own) return true;
  const at = recipient.lastIndexOf("@");
  return (
    env.MAIL_CATCH_ALL === "1" &&
    at > 0 &&
    recipient.slice(at) === own.slice(own.lastIndexOf("@"))
  );
}
