# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Compare the entire reachable labeled graph and verdict from Yarn and Java TLC."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

if not __debug__:
    sys.exit("Formal checks require Python assertions")

root = Path("target/formal").resolve()
root.mkdir(parents=True, exist_ok=True)
jar = root / "tla2tools.jar"
if not jar.exists():
    subprocess.run(["curl", "-fsSL", "--max-time", "90", "-o", jar,
                    "https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar"], check=True)
assert hashlib.sha256(jar.read_bytes()).hexdigest() == "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
packages = json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"]))
assert {p["name"] for p in packages["packages"]} == {"bboxy450-mail-worker"}, "update crate inventory"
subprocess.run(["cargo", "run", "--locked", "--example", "model", "--", root], check=True)

for name, expected in [("MailboxDelivery", "pass"), ("BrokenDelivery", "safety"), ("SubmitOnce","pass"), ("BrokenSubmit","safety"), ("RelayCursor","pass"), ("BrokenCursor","safety"), ("StalledCursor","liveness"), ("NamedGrant","pass"), ("BrokenNamedGrant","safety")]:
    cmd = ["java", "-Xmx256m", "-cp", jar, "tlc2.TLC", "-workers", "1", "-cleanup"]
    for graph in (True, False):
        opts = ["-dump", "dot,actionlabels", f"{name}.dot"] if graph else []
        cfg = name + ("Graph" if graph else "") + ".cfg"
        run = subprocess.run(cmd + opts + ["-config", cfg, name], cwd=root, timeout=60,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        (root / (cfg + ".log")).write_text(run.stdout)
        if graph or expected == "pass":
            assert run.returncode == 0 and "No error has been found" in run.stdout, run.stdout
        elif expected=="liveness":
            assert run.returncode==13 and "Temporal properties were violated" in run.stdout, run.stdout
        else:
            assert run.returncode == 12 and re.search(r"Invariant Inv\d+ is violated", run.stdout), run.stdout
    dot = (root / f"{name}.dot").read_text()
    nodes = {key: tuple(map(int, re.findall(r'v\d+ = (\d+)', label))) for key, label in
             re.findall(r'^(-?\d+) \[label="([^"]+)"', dot, re.M)}
    actual = {(nodes[a], int(action), nodes[b]) for a,b,action in
              re.findall(r'^(-?\d+) -> (-?\d+) \[label="A(\d+)"', dot, re.M)}
    states = {tuple(map(int,s.split(','))) for s in (root / f"{name}.states").read_text().splitlines()}
    edges = set()
    for line in (root / f"{name}.edges").read_text().splitlines():
        a, action, b = line.split('\t')
        edges.add((tuple(json.loads(a)), int(action), tuple(json.loads(b))))
    assert states and edges and (states, edges) == (set(nodes.values()), actual)
    print(f"{name}: {len(states)} states, {len(edges)} labeled transitions, {expected}; both checkers agree")

# Bind retained local evidence to the exact runtime, model and tool inputs.
files = ["Cargo.toml", "Cargo.lock", "package-lock.json", "wrangler.toml", "Makefile",
         "examples/model.rs", "verification/check.py", "tests/smoke.py", "worker/index.js"]
files += ["worker/api.js","swarm/SKILL.md","swarm/receptionist.py","scripts/install.py","scripts/onboard.py","tests/onboard.py","scripts/package.sh"]
files += [str(path) for path in sorted(Path("src").rglob("*.rs"))]
(root / "sources.json").write_text(json.dumps(
    {name: hashlib.sha256(Path(name).read_bytes()).hexdigest() for name in files}, indent=2))
