BINARY := liftgate
BIN_DIR ?= $(HOME)/.local/bin

.PHONY: all build test lint fmt install-local setup clean

all: lint test build

build:
	cargo build --release --locked

test:
	cargo test --locked

lint:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

fmt:
	cargo fmt

setup:
	bash ./install.sh

install-local: build
	mkdir -p $(BIN_DIR)
	install -m 755 target/release/$(BINARY) $(BIN_DIR)/$(BINARY)
	@echo "Installed to $(BIN_DIR)/$(BINARY)"

clean:
	cargo clean
