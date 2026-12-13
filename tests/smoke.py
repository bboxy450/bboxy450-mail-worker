# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Exercise Email Routing, persisted Durable Object storage and the public TLS handler."""
import base64
import contextlib
import hashlib
import imaplib
import os
from pathlib import Path
import secrets
import signal
import socket
import smtplib
import json
import runpy
import tomllib
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

if not __debug__:
    raise RuntimeError("Smoke checks require Python assertions")

ROOT = Path(__file__).resolve().parents[1]
ADDRESS = "mail@example.invalid"
RAW = (b"From: sender@example.org\r\nTo: mail@example.invalid\r\n"
       b"Subject: Smoke test\r\nMessage-ID: <smoke@example.org>\r\n"
       b"Content-Type: application/octet-stream\r\n\r\n" + b"binary\xff\x00" * 81000)


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


@contextlib.contextmanager
def runtime(directory, http):
    with (directory / "runtime.log").open("w+") as log:
        p = subprocess.Popen([ROOT / "node_modules/.bin/wrangler", "dev", "--local",
                              "-c", directory / "wrangler.toml", "--port", str(http),
                              "--inspector-port", str(port()), "--persist-to", directory / "state"],
                             cwd=ROOT, stdout=log, stderr=log, start_new_session=True,
                             env={**os.environ, "WRANGLER_SEND_METRICS": "false", "CI": "true"})
        try:
            for _ in range(200):
                if p.poll() is not None:
                    raise RuntimeError("Wrangler exited during startup")
                try:
                    with socket.create_connection(("127.0.0.1", http), timeout=.2):
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise TimeoutError("Wrangler startup timed out")
            yield
        except BaseException:
            log.seek(0)
            print(log.read()[-4500:])
            raise
        finally:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGTERM)
                p.wait(timeout=10)


def test(directory):
    http = port()
    origin = f"http://127.0.0.1:{http}"
    secret = secrets.token_urlsafe(32)
    (directory / ".dev.vars").write_text(f"MAIL_OWNER_TOKEN={secret}\n")
    config = (ROOT / "wrangler.toml").read_text().replace('"worker/index.js"', f'"{ROOT}/worker/index.js"')
    (directory / "wrangler.toml").write_text(config.replace('command = "make wasm"', 'command = ""') + '\nallowed_destination_addresses = ["customer@example.org"]\n')
    binary = ROOT / "target/debug/bboxy-mail"
    def cli(profile,*args,input="",ok=True,raw=False):
        p=subprocess.run([binary,"--config",directory/profile,"--json",*map(str,args)],input=input,text=True,capture_output=True,timeout=35)
        if ok:
            assert p.returncode==0,(args,p.stderr)
            return p.stdout if raw else json.loads(p.stdout)
        assert p.returncode!=0,args
        return p.stderr

    @contextlib.contextmanager
    def bridge():
        proc=subprocess.Popen([binary,"--config",directory/"client","bridge","--imap","0","--smtp","0"],stdout=subprocess.PIPE,text=True)
        try:
            settings=json.loads(proc.stdout.readline())
            yield [int(settings[k].split(":")[-1]) for k in ("imap","smtp")]
        finally:
            proc.terminate()
            proc.wait(timeout=10)

    def client():
        return imaplib.IMAP4("127.0.0.1", tcp, timeout=10)

    def deliver(address):
        req = urllib.request.Request(f"http://127.0.0.1:{http}/cdn-cgi/local/email?from=sender@example.org&to={address}", data=RAW)
        return urllib.request.urlopen(req, timeout=10).read()

    with runtime(directory, http):
        cli("owner","setup","--url",origin,input=secret)
        named_env = {**os.environ, "HOME": str(directory), "BBOXY_MAIL_CONFIG": str(directory / "owner")}
        token_path = directory / "pair-token"
        token_path.write_text(secret)
        token_path.chmod(0o600)

        def named(*args, ok=True):
            result = subprocess.run([binary, "--json", *map(str, args)], text=True, capture_output=True, env=named_env, timeout=15)
            assert (result.returncode == 0) == ok, (args, result.stderr)
            return json.loads(result.stdout) if ok else result.stderr

        assert named("list")["mailboxes"] == ["default"]
        assert named("setup", "--mailbox=other", f"--url={origin}", f"--token-file={token_path}")["role"] == "owner"
        assert named("info", "--mailbox=other")["address"] == ADDRESS
        grant = ("grant", "--mailbox=default", "--save-as=named-reader", "--", "named-reader", "reader")
        first = named(*grant)
        assert first == {"actor": "named-reader", "role": "reader", "profile": "named-reader"}
        assert named(*grant) == first
        assert named("grant", "--save-as=named-reader", "--", "wrong-actor", "reader", ok=False)
        assert named("info", "--mailbox=named-reader")["role"] == "reader"
        assert named("list")["mailboxes"] == ["default", "named-reader", "other"]
        assert named("revoke", "--", "named-reader") == {"revoked": "named-reader"}
        assert "401" in named("info", "--mailbox=named-reader", ok=False)
        child = subprocess.Popen([binary, "--json", "bridge", "--mailbox=default", "--imap=0", "--smtp=0", "--parent-pipe"],
                                 env=named_env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            listeners = json.loads(child.stdout.readline())
            assert listeners["imap"].startswith("127.0.0.1:") and listeners["smtp"].startswith("127.0.0.1:")
            child.stdin.close()
            assert child.wait(timeout=5) == 0
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        client_key=cli("owner","grant","desktop","client")["token"]
        cli("client","setup","--url",origin,input=client_key)
        assert (directory/"client").stat().st_mode & 0o077 == 0
        agent_key=cli("owner","grant","frontdesk","receptionist")["token"]
        cli("agent","setup","--url",origin,input=agent_key)
        cfg=directory/"bboxy.toml"
        cfg.write_text("[sidebar]\nconversation_fraction=0.45\n")
        workspace=directory/"project"
        for _ in range(2):
            cli("agent","install-swarm",workspace,"--term-config",cfg,"--destination","channels/office")
        parsed=tomllib.loads(cfg.read_text())
        assert parsed["roles"]["receptionist"]["class"]=="worker" and parsed["harnesses"]["mail"]["arguments"]==["pane"] and parsed["sidebar"]["conversation_fraction"]==.45
        auto=directory/"paired-project"
        for _ in range(2):
            installed=cli("owner","install-swarm",auto,"--actor","office","--term-config",cfg,"--destination","channels/office")
            assert installed["actor"]=="office"
        assert cli("agent","wait",0,"--timeout",0)["items"]==[]
        with bridge() as (tcp,smtp):
            with client() as c:
                c.login(ADDRESS, client_key)
                assert c.select("INBOX")[1] == [b"0"]
            try:
                deliver("other@example.invalid")
            except urllib.error.HTTPError as error:
                assert 400 <= error.code < 600
            with client() as c:
                c.login(ADDRESS, client_key)
                assert c.select()[1] == [b"0"]
            # Input crosses the SQL chunk boundary. Replay the identical envelope and bytes.
            deliver(ADDRESS)
            deliver(ADDRESS)
            with client() as c:
                c.login(ADDRESS, client_key)
                assert c.select()[1] == [b"1"]
                validity = c.response("UIDVALIDITY")[1]
                assert c.uid("search", None, "ALL")[1] == [b"1"]
                typ, data = c.uid("fetch", "1", "(UID BODY.PEEK[])")
                assert typ == "OK" and data[0][1] == RAW
                assert c.list()[1] == [b"() NIL INBOX"]
                kind, metadata = c.uid("fetch", "1", "(ENVELOPE BODYSTRUCTURE RFC822.SIZE)")
                assert kind == "OK" and b'"Smoke test"' in metadata[0]
                assert b'"application" "octet-stream"' in metadata[0]
                typ, partial = c.uid("fetch", "1", "(BODY.PEEK[]<12.19>)")
                assert typ == "OK" and partial[0][1] == RAW[12:31]
                assert c.uid("search", None, "UNSEEN")[1] == [b"1"]
                assert c.uid("store", "1", "+FLAGS", "(\\Seen)")[0] == "OK"
    with runtime(directory, http), bridge() as (tcp,smtp):
        c = client()
        try:
            c.login(ADDRESS, "incorrect")
        except imaplib.IMAP4.error:
            pass
        else:
            raise AssertionError("incorrect password accepted")
        finally:
            c.shutdown()
        with client() as c:
            c.login(ADDRESS, client_key)
            assert c.select(readonly=True)[1] == [b"1"]
            assert c.response("UIDVALIDITY")[1] == validity
            assert c.uid("search", None, "SEEN")[1] == [b"1"]
            typ, data = c.uid("fetch", "1", "(BODY.PEEK[HEADER.FIELDS (SUBJECT)])")
            assert typ == "OK" and data[0][1] == b"Subject: Smoke test\r\n\r\n"
            assert c.uid("store", "1", "-FLAGS", "(\\Seen)")[0] == "NO"
        job=runpy.run_path(str(workspace/".bboxy/skills/mail-receptionist/receptionist.py"))
        arrival=job["next_mail"](timeout=0)
        metadata = named("read", "--metadata", "--mailbox=other", "--", 1)
        assert metadata["subject"] == "Smoke test"
        first_page = named("read", "--raw-offset=0", "--", 1)
        assert first_page["sha256"] == hashlib.sha256(RAW).hexdigest()
        assert first_page["bytes"] == len(RAW)
        offset = first_page["next_offset"]
        assert offset == 49152 and base64.b64decode(first_page["base64"]) == RAW[:offset]
        second_page = named("read", f"--raw-offset={offset}", "--", 1)
        assert base64.b64decode(second_page["base64"]) == RAW[offset:second_page["next_offset"]]
        assert arrival["uid"]==1
        class Bus:
            def __init__(self):
                self.stored={}
            def orient(self):
                return {"actor":{"swarm_id":"office","seat_id":"reception","process_generation":1}}
            def message_send(self,**args):
                assert args["destination"]=="channels/office"
                previous=self.stored.setdefault(args["op_id"],args)
                assert previous==args
                if len(self.stored)==1 and not hasattr(self,"lost"):
                    self.lost=True
                    raise ConnectionError("stored but response lost")
                return {"kind":"stored","status":"accepted","message":{"envelope":{"id":args["op_id"]}}}
        bus=Bus()
        def handle(destination="channels/office"):
            return job["finish"](bus,arrival["cursor"],1,"relay","Customer requested a callback",destination)
        try:handle("channels/unapproved")
        except ValueError:pass
        else:raise AssertionError("unapproved relay")
        try:handle()
        except ConnectionError:pass
        else:raise AssertionError("missing interrupted handoff")
        assert handle()["uid"]==1 and len(bus.stored)==1
        assert handle()["already_handled"]
        draft=("draft","reply-1","customer@example.org","Re: callback","--uid","1")
        created=cli("agent",*draft,input="Can we talk Monday?")
        assert created["revision"]==1 and cli("agent",*draft,input="Can we talk Monday?")==created
        assert "403" in cli("agent","send","reply-1",1,ok=False)
        cli("owner","pause","--uid",1)
        assert "409" in cli("agent",*draft,"--revision","1",input="Different",ok=False)
        cli("owner","resume","--uid",1)
        cli("owner",*draft,"--revision","1",input="Monday works.")
        assert "409" in cli("owner","send","reply-1",1,ok=False)
        sent=cli("owner","send","reply-1",2)
        assert sent["state"]=="sent" and cli("owner","send","reply-1",2)==sent
        cli("owner","draft","uncertain","blocked@example.org","Retry test",input="Synthetic failure")
        for _ in range(2):
            assert "unknown" in cli("owner","send","uncertain",1,ok=False)
        events=cli("owner","changes",0)["items"]
        assert sum(e["kind"]=="submission-started" and e["detail"]["id"]=="uncertain" for e in events)==1
        view=cli("owner","pane","--once",raw=True)
        assert "Smoke test" in view and "frontdesk" in view and "submitted" in view and "relayed" in view
        screen=subprocess.run([binary,"--config",directory/"owner","pane"],input="1\ndraft reply-1\ninbox\nquit\n",text=True,capture_output=True,timeout=10,check=True).stdout
        assert "Monday works." in screen and "Draft reply-1" in screen
        with smtplib.SMTP("127.0.0.1",smtp,timeout=10) as outgoing:
            outgoing.login(ADDRESS,client_key)
            msg=f"From: {ADDRESS}\r\nTo: customer@example.org\r\nSubject: Bridge\r\nMessage-ID: <bridge@example.invalid>\r\n\r\nReply"
            assert outgoing.sendmail(ADDRESS,"customer@example.org",msg)=={}
            assert outgoing.sendmail(ADDRESS,"customer@example.org",msg)=={}
            try:outgoing.sendmail(ADDRESS,"customer@example.org",msg.replace("From: "+ADDRESS,"From: forged@example.org"))
            except smtplib.SMTPDataError as e:assert e.smtp_code==554
            else:raise AssertionError("forged From")
        audit=cli("owner","changes",0)["items"]
        assert len([e for e in audit if e["kind"]=="submitted"])==2
        cli("owner","revoke","frontdesk")
        assert "401" in cli("agent","info",ok=False)
        with client() as writer, client() as stale:
            writer.login(ADDRESS, client_key)
            stale.login(ADDRESS, client_key)
            writer.select()
            stale.select()
            assert writer.store("1", "+FLAGS", "(\\Deleted)")[0] == "OK"
            assert writer.expunge()[1] == [b"1"]
            assert stale.fetch("1", "(UID)")[0] == "NO"
            assert stale.noop()[0] == "OK"
            assert stale.response("EXPUNGE")[1] == [b"1"]
            deliver(ADDRESS)
            assert writer.select()[1] == [b"0"]
            assert writer.response("UIDNEXT")[1] == [b"2"]
    print("Worker, IMAP/SMTP bridge, role setup, receptionist relay replay, drafts, submission, pane, revocation and restart passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as path:
        test(Path(path))
