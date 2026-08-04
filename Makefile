PREFIX ?= $(HOME)/.local/bin

.PHONY: build test install uninstall

build:
	cargo build --release

test:
	cargo test

install: build
	install -Dm755 target/release/papercut $(PREFIX)/papercut
	@echo "installed to $(PREFIX)/papercut"

uninstall:
	rm -f $(PREFIX)/papercut
