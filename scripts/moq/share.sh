# ./moq tasks for several checkouts that build on one machine: reuse-build and one-build. Sourced by ./moq; it has no
# main of its own.
# shellcheck shell=bash

# ========== reuse-build ==========

# Clone the finished third-party units of another checkout's target/ into this one's.
#
# Cargo names a unit by a hash of the compiler, the profile, the features and the dependency graph, and a crate from a
# registry or a git repository has the same hash in every checkout, so its unit is as good here as there. A crate of
# the workspace is named by its path in the workspace, so another checkout's would be taken as fresh with other code in
# it: those never come along. They are the packages Cargo.lock gives no source, in either checkout.
task_reuse_build() {
    local from=${1:-}
    [ $# -le 1 ] || die "reuse-build takes one argument, the checkout to take from"
    if [ -z "$from" ]; then
        from=$(git -C "$ROOT" worktree list --porcelain 2>/dev/null | sed -n '1s/^worktree //p')
        [ -n "$from" ] || die "reuse-build: name the checkout to take from"
    fi
    from=$(cd "$from" 2>/dev/null && pwd -P) || die "reuse-build: no directory $1"
    [ "$from" != "$(cd "$ROOT" && pwd -P)" ] || die "reuse-build: $from is this checkout; name another one$(reuse_build_others)"
    [ -f "$from/Cargo.lock" ] || die "reuse-build: $from has no Cargo.lock"
    # not a pipe to grep -q, whose early end pipefail takes for a failure
    [ -n "$(reuse_build_profiles "$from")" ] ||
        die "reuse-build: $from/target has no build of Cargo 1.100 or later$(reuse_build_others)"
    if dry_run; then
        reuse_build_profiles "$from" | while IFS= read -r profile; do
            info "reuse-build: would clone the third-party crates of $from/target/$profile"
        done
        return 0
    fi
    need_tool perl awk
    if [ "${MOQ_REUSE_LOCKED:-}" != "$from" ]; then
        # a shared lock on each profile there: cargo holds it alone while it writes, so a unit is never taken half made
        local locks=() profile lock
        while IFS= read -r profile; do
            for lock in "$from/target/$profile/.cargo-lock" "$from/target/$profile/.cargo-build-lock"; do
                [ ! -f "$lock" ] || locks+=("$lock")
            done
        done < <(reuse_build_profiles "$from")
        MOQ_REUSE_LOCKED=$from perl -MFcntl=:flock -e '
            my (@held, $said);
            while (@ARGV && (my $file = shift) ne "--") {
                open(my $fh, "<", $file) or die "moq: reuse-build: could not open $file: $!\n";
                if (!flock($fh, LOCK_SH | LOCK_NB)) {
                    print STDERR "moq: reuse-build: waiting for the build in $ENV{MOQ_REUSE_LOCKED}\n" unless $said++;
                    flock($fh, LOCK_SH) or die "moq: reuse-build: could not lock $file: $!\n";
                }
                push @held, $fh;
            }
            system @ARGV; exit($? == -1 || ($? & 127) ? 1 : $? >> 8);
        ' ${locks[@]+"${locks[@]}"} -- "$MOQ" reuse-build "$from"
        return $?
    fi
    reuse_build_run "$from"
}

# The profiles of the checkout $1 that have units in the layout of Cargo 1.100: target/<profile>/build/<package>/<hash>/.
reuse_build_profiles() {
    local dir
    for dir in "$1"/target/*/build; do
        ! ls -d "$dir"/*/????????????????/ >/dev/null 2>&1 || basename "$(dirname "$dir")"
    done
}

# The other worktrees with a build, for a message.
reuse_build_others() {
    local tree others=
    while IFS= read -r tree; do
        [ "$tree" != "$ROOT" ] && [ -n "$(reuse_build_profiles "$tree")" ] || continue
        others="$others $tree"
    done < <(git -C "$ROOT" worktree list --porcelain 2>/dev/null | sed -n 's/^worktree //p')
    [ -z "$others" ] || printf ' (with a build:%s)' "$others"
}

reuse_build_run() {
    local from=$1 own profile crate name unit to staged count=0 clone=(cp -cRp)
    [ "$(uname -s)" = Darwin ] || clone=(cp -a --reflink=always)
    own=$(awk '
        function put() { if (name != "" && !source) print name }
        /^\[\[package\]\]/ { put(); name = ""; source = 0 }
        /^name = / { gsub(/^name = "|"$/, ""); name = $0 }
        /^source = / { source = 1 }
        END { put() }' "$from/Cargo.lock" && awk '
        function put() { if (name != "" && !source) print name }
        /^\[\[package\]\]/ { put(); name = ""; source = 0 }
        /^name = / { gsub(/^name = "|"$/, ""); name = $0 }
        /^source = / { source = 1 }
        END { put() }' "$ROOT/Cargo.lock") || die "reuse-build: could not read Cargo.lock"
    [ -n "$own" ] || die "reuse-build: Cargo.lock names no crate of the workspace"
    mkdir -p "$ROOT/target" || die "reuse-build: could not make target/"
    # A clone is renamed into place whole, so an interrupted run leaves nothing cargo reads.
    staged=$(mktemp -d "$ROOT/target/.reuse-build.XXXXXX") || die "reuse-build: could not make a directory in target/"
    # shellcheck disable=SC2064
    trap "rm -rf $(printf '%q' "${staged:?}")" EXIT
    while IFS= read -r profile; do
        to=$ROOT/target/$profile/build
        mkdir -p "$to" || die "reuse-build: could not make $(rel "$to")"
        for crate in "$from/target/$profile/build"/*/; do
            crate=${crate%/}
            name=${crate##*/}
            case $'\n'$own$'\n' in *$'\n'"$name"$'\n'*) continue ;; esac
            if [ ! -e "$to/$name" ]; then
                "${clone[@]}" "$crate" "$staged/$name" 2>"$staged/.error" || reuse_build_failed "$staged/.error"
                mv "$staged/$name" "$to/$name" || die "reuse-build: could not write $(rel "$to/$name")"
                count=$((count + 1))
                continue
            fi
            for unit in "$crate"/*/; do
                unit=${unit%/}
                [ ! -e "$to/$name/${unit##*/}" ] || continue
                "${clone[@]}" "$unit" "$staged/unit" 2>"$staged/.error" || reuse_build_failed "$staged/.error"
                mv "$staged/unit" "$to/$name/${unit##*/}" || die "reuse-build: could not write $(rel "$to/$name")"
                count=$((count + 1))
            done
        done
    done < <(reuse_build_profiles "$from")
    info "reuse-build: cloned $count third-party crates and units of $from/target; a build here compiles the workspace's own"
}

reuse_build_failed() {
    die "reuse-build: the file system could not clone (APFS, Btrfs and XFS can, within one volume): $(head -n 1 "$1")"
}

# ========== one-build ==========

# Run a command that compiles when no other one-build of this user does. The lock is the machine's, not a checkout's:
# cargo's own keeps two builds out of one target/, and nothing keeps ten checkouts from compiling at once.
task_one_build() {
    [ $# -gt 0 ] || die "one-build needs a command, such as: ./moq one-build cargo test -p moqui-core"
    [ "${MOQ_ONE_BUILD:-}" != held ] || exec_cmd "$@"
    dry_run && { show_cmd "$@"; return 0; }
    need_tool perl
    # What cargo test, bench and run start after the compile holds no lock, so tests of two checkouts may overlap.
    if [ "$1" = cargo ]; then
        local arg compile=() no_run=
        for arg in "$@"; do
            [ "$arg" != -- ] || break
            [ "$arg" != --no-run ] || no_run=1
            compile+=("$arg")
        done
        case ${2:-} in
            test | t | bench)
                [ -n "$no_run" ] || { one_build_locked "${compile[@]}" --no-run && exec "$@"; return $?; }
                ;;
            run | r)
                compile[1]=build
                one_build_locked "${compile[@]}" && exec "$@"
                return $?
                ;;
        esac
    fi
    one_build_locked "$@"
}

# The command under the lock. perl holds it, passes on a signal that ends the task, and waits, so the lock is never let
# go while the command still compiles. The file names who has it, for the ones that wait.
one_build_locked() {
    local dir=${XDG_CACHE_HOME:-$HOME/.cache}/moqui
    mkdir -p "$dir" || die "one-build: could not make $dir"
    MOQ_ONE_BUILD=held perl -MFcntl=:flock,:seek -e '
        my $file = shift;
        my $root = shift;
        open(my $fh, "+>>", $file) or die "moq: one-build: could not open $file: $!\n";
        if (!flock($fh, LOCK_EX | LOCK_NB)) {
            seek($fh, 0, SEEK_SET);
            my $who = <$fh> // "another build";
            chomp $who;
            print STDERR "moq: one-build: waiting for $who\n";
            flock($fh, LOCK_EX) or die "moq: one-build: could not lock $file: $!\n";
        }
        truncate($fh, 0);
        $fh->autoflush(1);
        print $fh join(" ", @ARGV), " in $root\n";
        my $pid = fork() // die "moq: one-build: could not start the command: $!\n";
        if (!$pid) { exec { $ARGV[0] } @ARGV or do { print STDERR "moq: one-build: $ARGV[0]: $!\n"; exit 127 } }
        $SIG{$_} = do { my $name = $_; sub { kill $name, $pid } } for qw(TERM HUP);
        $SIG{INT} = "IGNORE";    # the terminal sends it to the command too
        1 while waitpid($pid, 0) == -1 && $!{EINTR};
        my $status = $?;
        truncate($fh, 0);
        exit($status & 127 ? 128 + ($status & 127) : $status >> 8);
    ' "$dir/one-build.lock" "$ROOT" "$@"
}

# ========== help ==========

help_reuse_build() {
    cat <<'EOF'
Copies the finished third-party crates of another checkout's target/ into this one's, so that the first build
of a new worktree compiles only the crates of the workspace:

  ./moq reuse-build                  from the main checkout
  ./moq reuse-build ../mr-moqui-2    from another one

It takes under a minute and no disk space, since the file system clones the files (APFS on macOS; Btrfs or XFS
on Linux) and both checkouts must be on one volume. A crate of the workspace is never taken: cargo would hold
the other checkout's for this one's. What this target/ has already stays. It waits for a build that is running
in the other checkout.

Take from a checkout with the same Cargo.lock, or nearly; cargo compiles what differs. ./moq tidy-cargo removes
what is not used here.
EOF
}

help_one_build() {
    cat <<'EOF'
Runs a command that compiles, one at a time on this machine: a second one-build, in any checkout, waits for the
first and says for which. For agents and worktrees that would else compile side by side:

  ./moq one-build cargo lint
  ./moq one-build cargo test -p moqui-core --lib -- user::
  ./moq one-build ./moq build

After cargo test, bench or run has compiled, the tests or the program run without the lock. The exit status is
the command's. A build started without one-build neither waits nor is waited for.

The lock is ~/.cache/moqui/one-build.lock (under XDG_CACHE_HOME when it is set); it is free again when the
command ends, however it ends.
EOF
}
