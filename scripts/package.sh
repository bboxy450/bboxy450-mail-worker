#!/bin/sh
# bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
set -eu
signer=9B07E849480C68328CA20684844ECC0587DE7AB0
cargo build --locked --release --bin bboxy-mail
dist=target/dist
mkdir -p "$dist"
asset=bboxy-mail-$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)
cp target/release/bboxy-mail "$dist/$asset"
digest=$(shasum -a 256 "$dist/$asset" | cut -d' ' -f1)
sed "s/^ASSET_SHA256 = {}$/ASSET_SHA256 = {\"$asset\": \"$digest\"}/" scripts/install.py > "$dist/install.py"
grep -q "\"$asset\": \"$digest\"" "$dist/install.py"
gpg --armor --export "$signer" > "$dist/publisher.asc"
for file in "$dist/$asset" "$dist/install.py"; do
    gpg --batch --yes --armor --detach-sign --local-user "$signer" "$file"
    gpg --verify "$file.asc" "$file"
done
