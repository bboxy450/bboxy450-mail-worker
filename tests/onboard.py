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
catch_all={"name":"old","enabled":True,"matchers":[{"type":"all"}],"actions":[{"type":"forward","value":["old@example.org"]}]}
variables=[]
with tempfile.TemporaryDirectory() as directory:
    profile=Path(directory)/"owner"
    def fetch(req,timeout):
        path=req.full_url
        if ".workers.dev" in path:
            assert req.headers["Authorization"]=="Bearer "+json.loads(profile.read_text())["token"]
            assert req.get_header("User-agent")=="bboxy-mail-onboard","workers.dev refuses the default Python agent"
            return io.BytesIO(json.dumps({"address":address,"role":"owner"}).encode())
        if path.endswith("/zones/"+zone):result={"name":"example.org","account":{"id":account}}
        elif path.endswith("/email/routing"):result={"enabled":True}
        elif path.endswith("/subdomain"):result={"subdomain":"fixture"}
        elif path.endswith("/scripts"):result=[]
        elif path.endswith("/rules/catch_all"):
            if req.data:
                assert req.get_method()=="PUT"
                catch_all.clear();catch_all.update(json.loads(req.data))
            result=dict(catch_all)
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
        variables.append([args[i+1] for i,x in enumerate(args) if x=="--var"])
    argv=[str(script),"--account",account,"--zone",zone,"--address",address,"--apply","--profile",str(profile)]
    with patch.object(sys,"argv",argv),patch.dict(os.environ,{"CLOUDFLARE_API_TOKEN":"fixture"}),patch("urllib.request.urlopen",fetch),patch.object(subprocess,"run",deploy):
        runpy.run_path(str(script),run_name="__main__")
        original=profile.read_bytes()
        runpy.run_path(str(script),run_name="__main__")
        assert len(rules)==1 and len(deployed)==2 and original==profile.read_bytes()
        # Without the flag the zone's catch-all is never touched and the Worker stays exact.
        assert catch_all["actions"][0]["type"]=="forward" and variables[-1]==[f"MAIL_ADDRESS:{address}"]
        out=io.StringIO()
        with patch.object(sys,"argv",argv+["--catch-all"]),patch("sys.stdout",out):runpy.run_path(str(script),run_name="__main__")
        done=json.loads(out.getvalue())
        assert catch_all=={"name":deployed[-1],"enabled":True,"matchers":[{"type":"all"}],"actions":[{"type":"worker","value":[deployed[-1]]}]}
        assert variables[-1]==[f"MAIL_ADDRESS:{address}","MAIL_CATCH_ALL:1"]
        assert done["replaced_catch_all"]["actions"]==[{"type":"forward","value":["old@example.org"]}],"the replaced rule is the rollback"
        with patch.object(sys,"argv",argv+["--catch-all"]),patch("sys.stdout",out:=io.StringIO()):runpy.run_path(str(script),run_name="__main__")
        assert json.loads(out.getvalue())["replaced_catch_all"] is None,"a second run changes nothing"
        deployed[:]=deployed[:2]
        rules[0]["actions"]=[{"type":"forward","value":["old@example.org"]}]
        try:runpy.run_path(str(script),run_name="__main__")
        except SystemExit as error:assert "conflicts" in str(error)
        else:raise AssertionError("conflicting delivery route was replaced")
        assert len(deployed)==2
print("Onboarding resumed with the original key, protected the existing mail route and cut the catch-all over only when asked")
