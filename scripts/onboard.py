#!/usr/bin/env python3
# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
"""Plan or deploy a mailbox to an explicitly selected Cloudflare account and zone."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import tempfile
import urllib.request

ROOT=Path(__file__).resolve().parents[1]
API="https://api.cloudflare.com/client/v4"


def main():
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--account",required=True)
    cli.add_argument("--zone",required=True)
    cli.add_argument("--address",required=True)
    cli.add_argument("--catch-all",action="store_true",help="every address on the domain is an alias: the zone's catch-all rule is pointed at this mailbox, replacing whatever it did")
    cli.add_argument("--apply",action="store_true")
    cli.add_argument("--from-name",help="Display name on sent drafts; repeat it on every redeploy")
    cli.add_argument("--profile",type=Path,default=Path.home()/".config/bboxy-mail/profile.json")
    args=cli.parse_args()
    address=args.address.lower()
    if not all(re.fullmatch("[0-9a-f]{32}",v) for v in (args.account,args.zone)) or not re.fullmatch(r"[a-z0-9._+-]+@[a-z0-9.-]+\.[a-z]{2,}",address):
        raise SystemExit("Provide a valid mailbox address and 32-character account and zone IDs.")
    name="bboxy-mail-"+hashlib.sha256(address.encode()).hexdigest()[:12]
    plan={"account":args.account,"zone":args.zone,"address":address,"from_name":args.from_name,"worker":name,"scope":"one exact routing rule, Worker and owner profile"+(", and the zone's catch-all rule" if args.catch_all else ""),"profile":str(args.profile)}
    if not args.apply:
        print(json.dumps(plan));return
    def api(path,payload=None,method=None):
        data=json.dumps(payload).encode() if payload is not None else None
        req=urllib.request.Request(API+path,data=data,method=method,headers={"Authorization":"Bearer "+os.environ["CLOUDFLARE_API_TOKEN"],"Content-Type":"application/json"})
        with urllib.request.urlopen(req,timeout=30) as res:
            envelope=json.load(res)
        if not envelope["success"]:raise RuntimeError("Cloudflare API request failed")
        return envelope
    zone=api("/zones/"+args.zone)["result"]
    if zone["account"]["id"]!=args.account or zone["name"].lower()!=address.split("@")[1]:
        raise SystemExit("Zone and mailbox domain must match the selected account.")
    base=f"/zones/{args.zone}/email/routing"
    if not api(base)["result"].get("enabled"):raise SystemExit("Enable Email Routing and verify MX before this cutover.")
    subdomain=api(f"/accounts/{args.account}/workers/subdomain")["result"]["subdomain"]
    origin=f"https://{name}.{subdomain}.workers.dev"
    # Inspect every page before mutating. An existing manually configured rule belongs to its owner.
    found=False
    page=1
    while True:
        response=api(f"{base}/rules?page={page}&per_page=50")
        for rule in response["result"]:
            if any(m.get("value","").lower()==address for m in rule.get("matchers",[])):
                if not rule["enabled"] or rule["actions"]!=[{"type":"worker","value":[name]}]:
                    raise SystemExit("Existing routing rule conflicts. Resolve the exact-address cutover first.")
                found=True
        if page>=response.get("result_info",{}).get("total_pages",1):break
        page+=1
    perms=0o077
    if args.profile.exists():
        if args.profile.stat().st_mode & perms:raise SystemExit("Owner profile must be private.")
        profile=json.loads(args.profile.read_text())
        if profile["url"]!=origin:raise SystemExit("Profile belongs to another mailbox.")
    else:
        # An existing deployment must be recovered using its owner profile, never silently re-keyed.
        scripts=api(f"/accounts/{args.account}/workers/scripts")["result"]
        if any(item.get("id")==name for item in scripts):raise SystemExit("Existing Worker requires its owner profile.")
        args.profile.parent.mkdir(parents=True,exist_ok=True)
        profile={"url":origin,"token":secrets.token_urlsafe(48)}
        with os.fdopen(os.open(args.profile,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600),"w") as f:
            json.dump(profile,f); f.flush();os.fsync(f.fileno())
    env={**os.environ,"CLOUDFLARE_ACCOUNT_ID":args.account,"CI":"true","WRANGLER_SEND_METRICS":"false"}
    # Supply the owner secret in the first deployment. Temporary secret material is private.
    with tempfile.TemporaryDirectory() as tmp:
        credentials=Path(tmp)/"secrets.json"
        credentials.write_text(json.dumps({"MAIL_OWNER_TOKEN":profile["token"]}))
        names=["--var",f"MAIL_FROM_NAME:{args.from_name}"] if args.from_name else []
        subprocess.run([ROOT/"node_modules/.bin/wrangler","deploy","--name",name,"--var",f"MAIL_ADDRESS:{address}",*(["--var","MAIL_CATCH_ALL:1"] if args.catch_all else []),*names,"--secrets-file",credentials],cwd=ROOT,env=env,check=True)
    # Confirm the deployed identity before connecting the mail route.
    req=urllib.request.Request(origin+"/v1/info",headers={"Authorization":"Bearer "+profile["token"],"User-Agent":"bboxy-mail-onboard"})  # workers.dev refuses urllib's default agent (403, error 1010)
    with urllib.request.urlopen(req,timeout=30) as res:identity=json.load(res)
    if identity.get("address")!=address or identity.get("role")!="owner":raise RuntimeError("Deployed mailbox identity mismatch")
    if not found:
        api(base+"/rules",{"name":name,"enabled":True,"matchers":[{"type":"literal","field":"to","value":address}],"actions":[{"type":"worker","value":[name]}]})
    replaced=None
    if args.catch_all:
        # The explicit cutover: the rule it replaces is printed, which is the rollback.
        wanted=[{"type":"worker","value":[name]}]
        current=api(base+"/rules/catch_all")["result"]
        if not current.get("enabled") or current.get("actions")!=wanted:
            replaced={k:current.get(k) for k in ("name","enabled","matchers","actions")}
            api(base+"/rules/catch_all",{"name":name,"enabled":True,"matchers":[{"type":"all"}],"actions":wanted},method="PUT")
    print(json.dumps({**plan,"origin":origin,"routing":"active",**({"catch_all":"active","replaced_catch_all":replaced} if args.catch_all else {})}))


if __name__=="__main__":main()
