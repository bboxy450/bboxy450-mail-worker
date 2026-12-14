#!/usr/bin/env python3
# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Install a signed bboxy-mail release without sudo. Emit JSON for agent installers."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import urllib.request

VERSION = "v0.2.1"
# Written by scripts/package.sh into the released copy of this file, which is itself
# signed: the asset digest lets a Mac without GnuPG verify the download.
ASSET_SHA256 = {}
ORIGIN = "https://github.com/bboxy450/bboxy450-mail-worker/releases/download/" + VERSION
SIGNER = "9B07E849480C68328CA20684844ECC0587DE7AB0"
TERM_SOURCE = "https://github.com/bboxy450/bboxy450-term.git"
TERM_COMMIT = "a67822241e555b4c25180bf3e989fafd1943a2de"


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--bin-dir", type=Path, default=Path.home()/".local/bin")
    ap.add_argument("--assets", type=Path, help="offline release asset directory")
    ap.add_argument("--with-term", action="store_true", help="install bboxy-term from pinned source on a Mac when absent")
    ap.add_argument("--plan", action="store_true")
    args = ap.parse_args()
    osname, machine = platform.system().lower(), platform.machine().lower()
    name = f"bboxy-mail-{osname}-{machine}"
    target = args.bin_dir/"bboxy-mail"
    term = next((p for p in [Path.home()/"Applications/bboxy450-term.app",Path("/Applications/bboxy450-term.app")]
                 if (p/"Contents/MacOS/bboxy450-term").is_file()),None)
    result = {"version":VERSION,"binary":str(target),"asset":name,"term":str(term) if term else None}
    if args.plan:
        print(json.dumps({**result,"would_build_term":args.with_term and term is None}))
        return
    if name!="bboxy-mail-darwin-arm64" and not args.assets:
        raise SystemExit("Prebuilt release is for Apple Silicon. On other desktop platforms use cargo install --locked --path .")
    with tempfile.TemporaryDirectory() as tmp:
        stage=Path(tmp)
        key_home=stage/"gpg"
        key_home.mkdir(mode=0o700)
        for file in ("publisher.asc",name,name+".asc"):
            if args.assets:
                shutil.copyfile(args.assets/file,stage/file)
            else:
                with urllib.request.urlopen(ORIGIN+"/"+file,timeout=90) as response, (stage/file).open("wb") as dest:
                    shutil.copyfileobj(response,dest)
        data=(stage/name).read_bytes()
        digest=hashlib.sha256(data).hexdigest()
        have_gpg=shutil.which("gpg") is not None
        if name in ASSET_SHA256:
            if digest!=ASSET_SHA256[name]:
                raise SystemExit(f"{name} has sha256 {digest}; this installer pins {ASSET_SHA256[name]}")
        elif not have_gpg:
            raise SystemExit("GnuPG is needed to verify this download and is not installed: brew install gnupg, "
                             "or use the install.py attached to the release, which pins the binary's SHA-256")
        if have_gpg:
            gpg=["gpg","--batch","--homedir",str(key_home)]
            subprocess.run(gpg+["--import",stage/"publisher.asc"],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
            verification=subprocess.run(gpg+["--status-fd","1","--verify",stage/(name+".asc"),stage/name],
                                        check=True,capture_output=True,text=True)
            if not any(line.startswith("[GNUPG:] VALIDSIG ") and SIGNER in (line.split()[2],line.split()[-1])
                       for line in verification.stdout.splitlines()):
                raise RuntimeError("Release signer does not match the pinned publisher")
        args.bin_dir.mkdir(parents=True,exist_ok=True)
        if not target.exists() or hashlib.sha256(target.read_bytes()).hexdigest()!=digest or not os.access(target,os.X_OK):
            with tempfile.NamedTemporaryFile(dir=args.bin_dir,delete=False) as new:
                new.write(data)
                os.fchmod(new.fileno(),0o755)
            os.replace(new.name,target)
        installed = subprocess.check_output([target, "--version"], text=True, timeout=10)
        result["version"] = "v" + installed.strip().split()[-1]
        result["sha256"]=digest
        if args.with_term and not term:
            if not have_gpg:
                raise SystemExit("--with-term verifies the bboxy-term source signature with GnuPG: brew install gnupg")
            if osname!="darwin":
                raise RuntimeError("the bundled desktop build currently requires macOS")
            source=stage/"term"
            subprocess.run(["git","init","-q",source],check=True)
            subprocess.run(["git","-C",source,"fetch","--depth=1",TERM_SOURCE,TERM_COMMIT],check=True)
            verified=subprocess.check_output(["git","-C",source,"log","-1","--format=%G? %GF",TERM_COMMIT],
                                             env={**os.environ,"GNUPGHOME":str(key_home)},text=True).strip().split()
            if len(verified)!=2 or verified[0] not in ("G","U") or verified[1]!=SIGNER:
                raise RuntimeError("unverified bboxy-term source")
            subprocess.run(["git","-C",source,"checkout","--detach",TERM_COMMIT],check=True)
            subprocess.run(["git","-C",source,"submodule","update","--init","--recursive","--depth","1"],check=True)
            subprocess.run(["make","install-unsigned",f"UNSIGNED_INSTALL_DIR={Path.home()/'Applications'}"],cwd=source,check=True)
            result["term"]=str(Path.home()/"Applications/bboxy450-term.app")
        print(json.dumps(result))


if __name__=="__main__":
    main()
