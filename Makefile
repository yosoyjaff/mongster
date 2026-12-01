# Mongster: native MongoDB GUI (GPUI).
# JOBS caps parallel rustc processes; each GPUI crate can take >1 GB of RAM.
JOBS ?= 4
PROFILE ?= native-dev
CARGO := CARGO_BUILD_JOBS=$(JOBS) cargo
APP := -p mongster --bin mongster

.PHONY: run build release check test fmt clippy clean licenses package install-dev uninstall-dev

run:
	$(CARGO) run --locked $(APP) --profile $(PROFILE)

build:
	$(CARGO) build --locked $(APP) --profile $(PROFILE)

release:
	$(CARGO) build --locked $(APP) --release

check:
	$(CARGO) check --locked --workspace --all-targets --profile $(PROFILE)

test:
	$(CARGO) test --locked --workspace --profile $(PROFILE)

fmt:
	cargo fmt --all

clippy:
	$(CARGO) clippy --locked --workspace --all-targets --profile $(PROFILE) -- -D warnings

# THIRD_PARTY_LICENSES.txt, which every package carries (docs/PACKAGING.md).
licenses:
	cargo about generate --locked -c packaging/licenses/about.toml \
		packaging/licenses/about.hbs -o THIRD_PARTY_LICENSES.txt

# Packages this machine's target into dist/, as the release workflow does:
#   make package VERSION=0.1.0
TARGET ?= $(shell rustc -vV | sed -n 's/^host: //p')
package: licenses
	$(CARGO) build --release --locked $(APP) --target $(TARGET)
	VERSION=$(VERSION) TARGET=$(TARGET) bash packaging/package.sh

# Linux: GNOME and KDE take a window's icon from an installed .desktop file
# named after its app id (app.mongster); without one, a development build
# shows a generic icon. This installs one for the current user that starts
# this checkout's development binary (make build first).
DATA ?= $(or $(XDG_DATA_HOME),$(HOME)/.local/share)
DEV_BIN := $(CURDIR)/target/$(PROFILE)/mongster
install-dev:
	install -d "$(DATA)/applications"
	sed -e 's|^Exec=.*|Exec=$(DEV_BIN)|' -e 's|^TryExec=.*|TryExec=$(DEV_BIN)|' \
		packaging/linux/app.mongster.desktop > "$(DATA)/applications/app.mongster.desktop"
	for size in 32 64 128 256 512; do \
		install -Dm644 crates/mongster/assets/app-icon/$${size}x$${size}.png \
			"$(DATA)/icons/hicolor/$${size}x$${size}/apps/app.mongster.png"; \
	done
	-update-desktop-database "$(DATA)/applications" 2>/dev/null
	-gtk-update-icon-cache -q -t "$(DATA)/icons/hicolor" 2>/dev/null

uninstall-dev:
	rm -f "$(DATA)/applications/app.mongster.desktop"
	rm -f "$(DATA)"/icons/hicolor/*/apps/app.mongster.png

clean:
	cargo clean
