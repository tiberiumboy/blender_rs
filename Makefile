default:
	make validate

validate:
	cargo update
	cargo check
	cargo clippy --all-targets
	cargo llvm-cov

build:
	cargo build --release

clean:
	cargo clean
