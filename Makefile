.PHONY: wasm verify formal smoke land
wasm:
	cargo build --locked --release --lib --example mail-servitor --target wasm32-unknown-unknown
	wasm-bindgen --target web --out-name mail --out-dir pkg --no-typescript target/wasm32-unknown-unknown/release/bboxy450_mail_worker.wasm
	cp target/wasm32-unknown-unknown/release/examples/mail_servitor.wasm pkg/mail_servitor.wasm

verify: formal smoke
	python3 tests/onboard.py
	node --test tests/recipient.test.mjs
	cargo fmt --check
	cargo test --locked

formal:
	python3 verification/check.py

smoke: wasm
	cargo build --locked --bin bboxy-mail
	python3 tests/smoke.py

land: verify
	git push origin HEAD:main

.PHONY: dist
dist:
	sh scripts/package.sh
