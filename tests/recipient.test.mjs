// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
// One mailbox, one address, unless catch-all makes its whole domain aliases.
import assert from "node:assert/strict";
import { test } from "node:test";
import { accepts } from "../worker/recipient.js";

const exact = { MAIL_ADDRESS: "Code@Example.org" };
const all = { ...exact, MAIL_CATCH_ALL: "1" };

test("the mailbox address is accepted in any case", () => {
  assert.ok(accepts(exact, "code@example.org"));
  assert.ok(accepts(exact, "CODE@EXAMPLE.ORG"));
});
test("without catch-all every other recipient is unknown", () => {
  for (const to of ["other@example.org", "code@example.com", ""])
    assert.equal(accepts(exact, to), false, to);
});
test("catch-all accepts every address on the mailbox's own domain", () => {
  for (const to of ["other@example.org", "Any.Alias+tag@EXAMPLE.org"])
    assert.ok(accepts(all, to), to);
});
test("catch-all never reaches another domain, a subdomain or a bare domain", () => {
  for (const to of [
    "code@example.com",
    "code@sub.example.org",
    "code@notexample.org",
    "@example.org",
    "example.org",
  ])
    assert.equal(accepts(all, to), false, to);
});
test("only the exact switch value turns catch-all on", () => {
  for (const value of ["true", "0", "", 1, undefined])
    assert.equal(accepts({ ...exact, MAIL_CATCH_ALL: value }, "other@example.org"), false);
});
