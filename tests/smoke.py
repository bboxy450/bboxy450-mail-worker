# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Exercise Email Routing, persisted Durable Object storage and the public TLS handler."""
import contextlib
import imaplib
import os
from pathlib import Path
import secrets
import signal
import socket
import ssl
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
def runtime(directory, http, tcp):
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
                    with socket.create_connection(("127.0.0.1", tcp), timeout=.2):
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
    http, tcp = port(), port()
    cert, key = directory / "cert.pem", directory / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                    "-keyout", key, "-out", cert], stderr=subprocess.DEVNULL, check=True)
    secret = secrets.token_urlsafe(32)
    (directory / ".dev.vars").write_text(f'IMAP_PASSWORD={secret}\nTLS_CERT="{cert.read_text()}"\nTLS_KEY="{key.read_text()}"\n')
    config = (ROOT / "wrangler.toml").read_text().replace('"worker/index.js"', f'"{ROOT}/worker/index.js"')
    (directory / "wrangler.toml").write_text(config.replace("8993", str(tcp)).replace('command = "make wasm"', 'command = ""'))
    tls = ssl.create_default_context(cafile=str(cert))

    def client():
        return imaplib.IMAP4_SSL("localhost", tcp, ssl_context=tls, timeout=10)

    def deliver(address):
        req = urllib.request.Request(f"http://127.0.0.1:{http}/cdn-cgi/local/email?from=sender@example.org&to={address}", data=RAW)
        return urllib.request.urlopen(req, timeout=10).read()

    with runtime(directory, http, tcp):
        with client() as c:
            c.login(ADDRESS, secret)
            assert c.select("INBOX")[1] == [b"0"]
        try:
            deliver("other@example.invalid")
        except urllib.error.HTTPError as error:
            assert 400 <= error.code < 600
        with client() as c:
            c.login(ADDRESS, secret)
            assert c.select()[1] == [b"0"]
        # Input crosses the SQL chunk boundary. Replay the identical envelope and bytes.
        deliver(ADDRESS)
        deliver(ADDRESS)
        with client() as c:
            c.login(ADDRESS, secret)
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
    with runtime(directory, http, tcp):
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
            c.login(ADDRESS, secret)
            assert c.select(readonly=True)[1] == [b"1"]
            assert c.response("UIDVALIDITY")[1] == validity
            assert c.uid("search", None, "SEEN")[1] == [b"1"]
            typ, data = c.uid("fetch", "1", "(BODY.PEEK[HEADER.FIELDS (SUBJECT)])")
            assert typ == "OK" and data[0][1] == b"Subject: Smoke test\r\n\r\n"
            assert c.uid("store", "1", "-FLAGS", "(\\Seen)")[0] == "NO"
        with client() as writer, client() as stale:
            writer.login(ADDRESS, secret)
            stale.login(ADDRESS, secret)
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
    print("IMAPS login, recipient isolation, duplicate delivery, binary MIME, flags and restart passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as path:
        test(Path(path))
