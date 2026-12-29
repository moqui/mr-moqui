# Contributions

How code from a pull request gets into an mr-* repository. Every repository has an `AUTHORS.md` with a Copyright
Waiver and a Grant of Patent License, and each has a list of signatures. Its Contributing section is the policy for
contributors: we accept code only from people who have signed, and from an account that has not signed we may take
the ideas but not the code. This page is for maintainers, and for the agents working for them. A pull request is a
merge request on a Smithy site; the rules are the same.

## Is it signed?

Where the repository is hosted decides how to check it.

### On Smithy

A repository on a Smithy site (mr-pass) with the agreement required (its group's or its own Settings, Agreement) checks
it for every merge request: the commit status `agreement/authors` of the merge request's head, which the branch rules
require, so the merge box refuses an unsigned one. It applies the rule below: the merge request's author and the
author of each of its commits have a line in both lists of `AUTHORS.md`, at the target branch or in the merge request
itself, each line added by a commit of that account. An account is known by its confirmed addresses, and for history
imported from GitHub by its linked GitHub login; the committer is not looked at. The merge request's page says who is
missing what, with a link that opens `AUTHORS.md` to sign. A bot's merge request waits (`pending`) while its operator
is not confirmed.

The check is the answer: a green `agreement/authors` is signed, a red one is not. Read the commit that added a signature
(the `git log -S` below) when a line looks like someone else's.

### On GitHub

For a repository still on GitHub, check every pull request in the repository it is for (each repository has its own
`AUTHORS.md`):

```sh
gh pr view <n> --json author,commits --jq '[.author.login] + [.commits[].authors[].login] | unique'
git log --follow --format='%h %an <%ae> %ad %s' --date=short -S'<login>' -- AUTHORS.md
```

- It is signed when the pull request's author and each author of its commits have a line in both lists of
  `AUTHORS.md` (under the Copyright Waiver and under the Grant of Patent License).
- Each signature must come from a commit by that account. The `git log -S` shows which commit added it, and who made
  that commit (`--follow` reaches back past a rename from `AUTHORS`).
- A pull request that carries another person's commits needs that person's signature too.
- A signature can be the first commit of the pull request itself. A pull request with only the signature is easiest
  to check and merge.

## Signed

Review and test it as the [Issue and Pull Request Guide](https://moqui.org/m/docs/moqui/Issue+and+Pull+Request+Guide)
says, and run the checks of a commit on its branch merged with the target branch
([Build-Test, Before a commit](../Build-Test.md#before-a-commit)): the specs and crate tests of what it touches. The next
[full run](../Build-Test.md#the-full-run) covers it with the other commits; CI's `check` pipeline runs the lints and the
framework's suite on every push, and a merged change that fails one fails it for
everyone. A pull request that fails a check is fixed, by its author or in a commit after the merge, before it counts as
done. Merge so that a signature commit keeps its author: a merge commit or a rebase, not squashed into another
person's work.

## Unsigned

Ask the author to sign, with a link to the Contributing section of `AUTHORS.md`. When they add the signature commit,
go on as for a signed pull request. A signature added later covers their earlier commits, since the statements cover
"any and all copyright interest in this software".

If they do not sign, close the pull request without merging or cherry-picking any of it. When the idea is wanted, write
the change again:

- Start from a description of what the change does and why: the pull request's text, or an issue written from it.
- Do not start from its diff, and do not give the diff to an AI tool to adapt. Taking the idea and not the code
  depends on the new change being written from the idea.
- Credit the idea in the new commit's message, by the pull request's number (`from #123`).

## Bots and AI tools

AI tools do not sign: the person who uses them and submits the work signs, and is responsible for it (the
[AI/LLM Policy](../../README.md#aillm-policy)). A pull request opened by a bot or app account counts as signed only
when the person who runs it has signed and says so on the pull request. Otherwise it is unsigned.

## At a release

`./moq release-audit` ([Build-Test, Before a release](../Build-Test.md#before-a-release)) checks every commit author
of every repository, not only a pull request's: each must have a line in both lists of that repository's `AUTHORS.md`.
Git names an author by name and address, a signature by legal name and username, so the audit joins them by the
`## Git History Authors` section at the bottom of `AUTHORS.md`, a fenced block of lines:

```text
dej@dejc.com                       jonesde
"willwei"                          ktdynamic
t3code@users.noreply.github.com    bot acetousk
noreply@anthropic.com              ai
```

An address or a quoted name, then the username, `ai` for an AI tool (its commits are its operator's), or
`bot <username>` for a bot that person runs. A repository's own block is read first, then mr-moqui's, which holds the
people who commit across the repositories and the AI tools. A GitHub noreply address needs no line; an author whose
legal name matches a signature is reported for a person to confirm with a line. When you merge a first contribution
from an address that is not there, add it in the same merge. No forge is asked: when an address cannot be placed from
the history (the commit that added a signature names its account's address), look its commit up on the forge by hand,
and leave a `#` comment for an author nobody can place.

The report lists each author as signed, in one list only, not signed, or with no line, and each signature first
committed by another account (expected for the lists carried over from mantle and Marble). A Board member reads it
before voting on the release.

## Contributors from before AUTHORS.md

People who committed before a repository had an `AUTHORS.md` are asked to sign it, each with a pull request that has
only the signature commit, in each repository they committed to.
