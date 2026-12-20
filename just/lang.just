# The Rust layer for qwark.
#
# bin/qwark is on PATH: `~/bin/qwark -> qwark/bin/qwark`. It is a PreToolUse
# hook, so it runs on every Bash call in every live session, and removing it
# changes what every agent on this machine may do; it does not merely degrade
# one program. `clean` below therefore does not touch it. silo dd24c42.

# Every part runs whatever the one before it said, so one red part does not
# leave the rest unjudged.

# everything: quality, tests, coverage, secrets, and the shipped rules
checks:
    #!/usr/bin/env bash
    set -uo pipefail
    failed=0
    just _verdict common-quality || failed=1
    just _verdict rust-std-quality || failed=1
    just leak-scan || failed=1
    just rules-suite || failed=1
    exit "$failed"

# Built from source, so bin/qwark, which is the live gate, is never rebuilt by
# this. The verdict is read out of the envelope, not the exit status. The
# envelope is indented, so its own `success` is the one two spaces in.

# every shipped rule triggered by a case, and every case given its verdict
rules-suite:
    #!/usr/bin/env bash
    set -uo pipefail
    mkdir -p .ephemera
    cargo run --quiet -- cases rules/testdata > .ephemera/rules-suite.json
    if grep -q '^  "success": true' .ephemera/rules-suite.json; then
        echo "pass  rules-suite  .ephemera/rules-suite.json"
    else
        echo "FAIL  rules-suite  .ephemera/rules-suite.json" >&2
        exit 1
    fi

# the suite, or the tests whose names hold a word
test *filter:
    cargo test {{ filter }}

# the suite with coverage, and the minimum enforced
coverage:
    @just _verdict rust-std-quality

# formatting verified, nothing written
format-check:
    cargo fmt --check

# formatting written
format:
    cargo fmt

# clippy over every target, warnings refused
lint:
    cargo clippy --all-targets -- -D warnings

# the optimised binary, under target/ and not in service
build:
    cargo build --release --locked

# whatever this language distributes
dist:
    @echo "dist: the binary is the distribution; see build"

# Compare bytes, not mtimes: `cp` sets a fresh timestamp whatever it copied.
# The new binary is tried on one harmless command first, since a gate that
# cannot run refuses every command in every session. It is then renamed over the
# old one, so a call made meanwhile finds one or the other and never a part.

# put the built binary in service
install: build
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p bin
    if cmp -s target/release/qwark bin/qwark; then
        echo "bin/qwark is current"
        exit 0
    fi
    cp target/release/qwark bin/.qwark.new
    bin/.qwark.new judge rules -- ls >/dev/null
    mv -f bin/.qwark.new bin/qwark
    echo "bin/qwark installed"

# bin/qwark is not removed. See the header, and just/base.just.

# remove run directories and build output
clean:
    rm -rf .bolt-* coverage.out
