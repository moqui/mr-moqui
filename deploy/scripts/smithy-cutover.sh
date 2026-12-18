#!/usr/bin/env bash
# Copy repositories from GitHub to Smithy and point local clones at Smithy (plan 17, Phase 2).
#
# Usage:
#   deploy/scripts/smithy-cutover.sh copy     <manifest>   # push all branches + tags to Smithy, then verify
#   deploy/scripts/smithy-cutover.sh verify   <manifest>   # compare GitHub and Smithy heads + tags only
#   deploy/scripts/smithy-cutover.sh rewire   <clone-dir> <smithy-path>  # origin -> Smithy, GitHub push off
#   deploy/scripts/smithy-cutover.sh rollback <clone-dir>  # origin -> GitHub again
#
# Manifest: one repository per line, `<github-owner/repo> <smithy-path>`; `#` starts a comment.
# Each Smithy repository must exist (empty is fine) before `copy`.
#
# Environment:
#   SMITHY_URL    Smithy base URL, for example https://git.example.lan (required)
#   SMITHY_USER   Smithy username (required for copy)
#   SMITHY_TOKEN  Smithy git-scoped access token (required for copy)
#   GITHUB_TOKEN  optional, for private GitHub repositories (default: `gh auth token` when gh is signed in)
#
# Tokens go to git through GIT_CONFIG_* environment variables, never through argv,
# so they do not show in the process list.
set -euo pipefail

die() { echo "smithy-cutover: $*" >&2; exit 1; }

smithy_url() { [[ -n "${SMITHY_URL:-}" ]] || die "set SMITHY_URL"; printf '%s/git/%s.git' "${SMITHY_URL%/}" "$1"; }
github_url() { printf 'https://github.com/%s.git' "$1"; }

# Run git with one basic-auth header for one URL prefix, passed in the environment.
git_auth() {
    local prefix="$1" user="$2" secret="$3"; shift 3
    if [[ -z "$secret" ]]; then GIT_TERMINAL_PROMPT=0 git "$@"; return; fi
    GIT_CONFIG_COUNT=1 \
    GIT_CONFIG_KEY_0="http.${prefix}.extraHeader" \
    GIT_CONFIG_VALUE_0="Authorization: Basic $(printf '%s:%s' "$user" "$secret" | base64 -w0)" \
    GIT_TERMINAL_PROMPT=0 git -c credential.helper= "$@"
}

# Read the GitHub token once: `gh auth token` can take seconds per call.
if [[ -z "${GITHUB_TOKEN+set}" ]] && command -v gh >/dev/null 2>&1; then
    GITHUB_TOKEN="$(timeout 20 gh auth token 2>/dev/null || true)"
fi

gh_git() { git_auth "https://github.com/" x-access-token "${GITHUB_TOKEN:-}" "$@"; }
smithy_git() { git_auth "${SMITHY_URL%/}/" "${SMITHY_USER:-}" "${SMITHY_TOKEN:-}" "$@"; }

refs_of() { # <runner> <url>: sorted heads + tags, peeled tags removed
    "$1" ls-remote --heads --tags "$2" | grep -v '\^{}$' | awk '{print $2, $1}' | sort
}

read_manifest() {
    [[ -f "$1" ]] || die "no manifest $1"
    grep -vE '^\s*(#|$)' "$1"
}

verify_one() {
    local gh_repo="$1" path="$2" a b
    a="$(refs_of gh_git "$(github_url "$gh_repo")")"
    b="$(refs_of smithy_git "$(smithy_url "$path")")"
    if [[ "$a" == "$b" ]]; then
        echo "OK   $gh_repo -> $path ($(wc -l <<<"$a") refs)"
    else
        echo "DIFF $gh_repo -> $path"
        diff <(echo "$a") <(echo "$b") | head -20 || true
        return 1
    fi
}

copy_one() {
    local gh_repo="$1" path="$2" tmp
    [[ -n "${SMITHY_USER:-}" && -n "${SMITHY_TOKEN:-}" ]] || die "set SMITHY_USER and SMITHY_TOKEN"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' RETURN
    gh_git clone --bare --quiet "$(github_url "$gh_repo")" "$tmp/repo.git"
    smithy_git -C "$tmp/repo.git" push --quiet "$(smithy_url "$path")" \
        'refs/heads/*:refs/heads/*' 'refs/tags/*:refs/tags/*'
    verify_one "$gh_repo" "$path"
}

cmd="${1:-}"; shift || true
case "$cmd" in
    copy|verify)
        manifest="${1:-}"; [[ -n "$manifest" ]] || die "usage: $cmd <manifest>"
        failed=0
        while read -r gh_repo path _; do
            [[ -n "$path" ]] || die "manifest line needs two fields: $gh_repo"
            if [[ "$cmd" == copy ]]; then copy_one "$gh_repo" "$path" || failed=$((failed + 1))
            else verify_one "$gh_repo" "$path" || failed=$((failed + 1)); fi
        done < <(read_manifest "$manifest")
        echo "smithy-cutover: $cmd done, $failed failed"
        [[ "$failed" -eq 0 ]]
        ;;
    rewire)
        dir="${1:-}" path="${2:-}"; [[ -d "$dir/.git" || -f "$dir/.git" ]] || die "usage: rewire <clone-dir> <smithy-path>"
        old="$(git -C "$dir" remote get-url origin)"
        git -C "$dir" remote get-url github >/dev/null 2>&1 || git -C "$dir" remote add github "$old"
        git -C "$dir" remote set-url --push github DISABLED-use-smithy
        git -C "$dir" remote set-url origin "$(smithy_url "$path")"
        git -C "$dir" fetch --quiet origin
        echo "rewired $dir: origin=$(git -C "$dir" remote get-url origin), github push disabled"
        ;;
    rollback)
        dir="${1:-}"; git -C "$dir" remote get-url github >/dev/null 2>&1 || die "$dir has no github remote to roll back to"
        git -C "$dir" remote set-url origin "$(git -C "$dir" remote get-url github)"
        git -C "$dir" remote remove github
        echo "rolled back $dir: origin=$(git -C "$dir" remote get-url origin)"
        ;;
    *) sed -n '2,20p' "$0"; exit 2 ;;
esac
