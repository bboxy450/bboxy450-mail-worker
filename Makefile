# ring needs a WebAssembly-capable compiler and archiver on macOS.
ifneq ($(wildcard /opt/homebrew/opt/llvm/bin/llvm-ar),)
export CC_wasm32_unknown_unknown = /opt/homebrew/opt/llvm/bin/clang
export AR_wasm32_unknown_unknown = /opt/homebrew/opt/llvm/bin/llvm-ar
endif
.PHONY: wasm verify formal smoke land
wasm:
	cargo build --locked --release --lib --target wasm32-unknown-unknown
	wasm-bindgen --target web --out-name mail --out-dir pkg --no-typescript target/wasm32-unknown-unknown/release/bboxy450_mail_worker.wasm

verify: formal smoke
	cargo fmt --check
	cargo test --locked

formal:
	python3 verification/check.py

smoke: wasm
	python3 tests/smoke.py

land: verify
	git push -u origin main
