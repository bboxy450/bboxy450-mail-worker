# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Drive the admin script against a disposable account API. Verify exact cutover and retry."""
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from unittest.mock import patch

script=Path(__file__).resolve().parents[1]/"scripts/onboard.py"
account="a"*32
zone="b"*32
address="me@example.org"
rules=[]
deployed=[]
with tempfile.TemporaryDirectory() as directory:
    profile=Path(directory)/"owner"
    def fetch(req,timeout):
        path=req.full_url
        if ".workers.dev" in path:
            assert req.headers["Authorization"]=="Bearer "+json.loads(profile.read_text())["token"]
            return io.BytesIO(json.dumps({"address":address,"role":"owner"}).encode())
        if path.endswith("/zones/"+zone):result={"name":"example.org","account":{"id":account}}
        elif path.endswith("/email/routing"):result={"enabled":True}
        elif path.endswith("/subdomain"):result={"subdomain":"fixture"}
        elif path.endswith("/scripts"):result=[]
        elif "/rules?" in path:result=rules
        elif path.endswith("/rules"):
            rule=json.loads(req.data)
            assert rule["matchers"]==[{"type":"literal","field":"to","value":address}]
            assert rule["actions"]==[{"type":"worker","value":[deployed[-1]]}]
            rules.append(rule);result={}
        else:raise AssertionError(path)
        return io.BytesIO(json.dumps({"success":True,"result":result}).encode())

    def deploy(args,**kwargs):
        assert kwargs["env"]["CLOUDFLARE_ACCOUNT_ID"]==account
        material=json.loads(Path(args[args.index("--secrets-file")+1]).read_text())
        assert material=={"MAIL_OWNER_TOKEN":json.loads(profile.read_text())["token"]}
        deployed.append(args[args.index("--name")+1])
    argv=[str(script),"--account",account,"--zone",zone,"--address",address,"--apply","--profile",str(profile)]
    with patch.object(sys,"argv",argv),patch.dict(os.environ,{"CLOUDFLARE_API_TOKEN":"fixture"}),patch("urllib.request.urlopen",fetch),patch.object(subprocess,"run",deploy):
        runpy.run_path(str(script),run_name="__main__")
        original=profile.read_bytes()
        runpy.run_path(str(script),run_name="__main__")
        assert len(rules)==1 and len(deployed)==2 and original==profile.read_bytes()
        rules[0]["actions"]=[{"type":"forward","value":["old@example.org"]}]
        try:runpy.run_path(str(script),run_name="__main__")
        except SystemExit as error:assert "conflicts" in str(error)
        else:raise AssertionError("conflicting delivery route was replaced")
        assert len(deployed)==2
print("Onboarding resumed with the original key and protected the existing mail route")
