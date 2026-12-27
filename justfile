set shell := ["bash", "-cu"]

default: check

# Full gate: format, lint, docs, every test.
ready: fmt lint doc test
  @echo "Ready to commit"

alias r := ready
alias c := check
alias t := test

check:
  cargo check --workspace --all-targets --all-features

test:
  cargo test --workspace --all-features

# Clippy over every target with warnings denied.
lint:
  cargo clippy --workspace --all-targets --all-features -- -D warnings

# The docs CI builds, with warnings denied as they are there. The
# exclusion is CI's, for the reason `ci.yml` gives.
doc:
  RUSTDOCFLAGS=-Dwarnings cargo doc --workspace --exclude ferrijs-cli --all-features --no-deps

# Benchmarks against the engine a consumer actually gets. `--quick`
# stops each case as soon as it converges; drop it for a publishable
# number.
bench *args:
  cargo bench --workspace {{args}}

# Format check.
fmt:
  cargo fmt --all -- --check

fmt-fix:
  cargo fmt --all

fix: fmt-fix
  cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged

# Run a target with the QuickJS leak dump on: every object still alive
# when the runtime is freed is listed, which is how a native closure
# that captured a JS value is found.
leak-check *args:
  cargo test -p ferrijs --features js-dump-leaks {{args}} -- --nocapture --test-threads=1
