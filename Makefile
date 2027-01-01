default:
	make validate

validate:
	cargo update
	cargo clippy --all-targets --fix --allow-dirty
	cargo llvm-cov

build:
	cargo build --release

clean:
	cargo clean
