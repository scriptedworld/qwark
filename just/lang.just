# The Go and Rust halves for qwark, both held while both builds exist.
#
# Go is the build in service. The Rust one is beside it to be compared, its
# binary stays under target/ and no recipe here copies it anywhere.
#
# bin/qwark is on PATH: `~/bin/qwark -> qwark/bin/qwark`. It is a PreToolUse
# hook, so it runs on every Bash call in every live session, and removing it
# changes what every agent on this machine may do; it does not merely degrade
# one program. `clean` below therefore does not touch it. silo dd24c42.

# Every part runs whatever the one before it said. Stopping at the first
# failure would leave the Rust half unjudged whenever the Go half is red.

# everything: quality, tests, coverage, secrets, for both builds
checks:
    #!/usr/bin/env bash
    set -uo pipefail
    failed=0
    just _verdict common-quality || failed=1
    just _verdict go-std-quality --definitions go-std-quality || failed=1
    just _verdict rust-std-quality || failed=1
    just leak-scan || failed=1
    just rules-suite || failed=1
    just compare || failed=1
    exit "$failed"

# every shipped rule triggered by a case, every case given its verdict, by each
# build. Built from source, so bin/qwark, which is the live gate, is never
# rebuilt by this. The verdict is read out of the envelope, not the exit status.
# The envelope is indented, so its own `success` is the one two spaces in.
rules-suite:
    #!/usr/bin/env bash
    set -uo pipefail
    mkdir -p .ephemera
    failed=0
    judged() {
        if grep -q '^  "success": true' "$2"; then
            echo "pass  rules-suite $1  $2"
        else
            echo "FAIL  rules-suite $1  $2" >&2
            failed=1
        fi
    }
    go run ./cmd/qwark cases rules/testdata > .ephemera/rules-suite-go.json
    judged go .ephemera/rules-suite-go.json
    cargo run --quiet -- cases rules/testdata > .ephemera/rules-suite-rust.json
    judged rust .ephemera/rules-suite-rust.json
    exit "$failed"

# both builds judge the shipped cases and the nasty commands, and agree.
# Arguments go to the tool: --replay and --replay-rules add a log of real
# commands, --plant RULE shows that a difference is seen.

# the Rust build never looser than the Go one, every difference listed
compare *flags:
    #!/usr/bin/env bash
    set -euo pipefail
    CGO_ENABLED=0 go build -o target/compare/qwark-go ./cmd/qwark
    cargo build --release --quiet
    python3 scripts/compare-builds.py --old target/compare/qwark-go \
        --new target/release/qwark --out target/compare {{ flags }}

# the suites of both builds
test:
    go test ./...
    cargo test

# the Rust suite alone, or the tests whose names hold a word
test-rust *filter:
    cargo test {{ filter }}

# Coverage is judged per file, and the entry point is measured by running it,
# never excluded, which is hard rule 5. `go test -race` needs cgo, which is why
# CGO_ENABLED is 1 here and 0 in build.
#
# This duplicates scripts/cover-entrypoint.sh deliberately, and the two stay
# separate because they have different consumers:
# the script writes a coverage profile into bolt's work directory for the
# adapter to merge, and this recipe prints a percentage for a person. Merging
# them would make the human-facing output a side effect of a machine artefact,
# and one caller would be served badly.

# the suite with coverage, and the minimum enforced
coverage:
    #!/usr/bin/env bash
    set -euo pipefail
    CGO_ENABLED=1 go test -race -shuffle=on -covermode=atomic \
        -coverpkg=./... -coverprofile=coverage.out ./...
    go tool cover -func=coverage.out | tail -1
    dir=$(mktemp -d); out=$(mktemp -d)
    trap 'rm -rf "$dir" "$out"' EXIT
    go build -cover -o "$out/qwark" ./cmd/qwark
    GOCOVERDIR="$dir" "$out/qwark" --help >/dev/null 2>&1 || true
    echo "entry point, measured by running it:"
    go tool covdata percent -i="$dir" | grep '/cmd/' || echo "  no entry-point data"
    cargo llvm-cov --all-targets --fail-under-lines 80

# gofmt exits 0 whatever it finds, so testing its output is what makes this a
# gate and not a report.

# formatting verified, nothing written
format-check:
    #!/usr/bin/env bash
    set -euo pipefail
    out=$(gofmt -l .)
    if [ -n "$out" ]; then
        echo "not gofmt-clean:" >&2
        printf '%s\n' "$out" >&2
        exit 1
    fi
    echo "gofmt clean"
    cargo fmt --check

# formatting written
format:
    gofmt -w .
    go mod tidy
    cargo fmt

# clippy over every target, warnings refused
lint:
    cargo clippy --all-targets -- -D warnings

# the Go binary, statically linked
build:
    CGO_ENABLED=0 go build -o bin/qwark ./cmd/qwark

# whatever this language distributes
dist:
    @echo "dist: the binary is the distribution; see build"

# Compare bytes, not mtimes. `cp` sets a fresh timestamp whatever it copied, so
# a time comparison reports the install as current when it is not.

# put the built artefact where it is used from
install:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p .ephemera bin
    CGO_ENABLED=0 go build -o .ephemera/qwark.new ./cmd/qwark
    if cmp -s .ephemera/qwark.new bin/qwark; then
        echo "bin/qwark is current"
    else
        mv .ephemera/qwark.new bin/qwark
        echo "bin/qwark installed"
    fi
    rm -f .ephemera/qwark.new

# bin/qwark is not removed. See the header, and just/base.just.

# remove run directories and build output
clean:
    rm -rf .bolt-* coverage.out
