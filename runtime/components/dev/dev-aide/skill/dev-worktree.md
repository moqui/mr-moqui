---
name: dev-worktree
title: Working in a worktree and landing it
description: Use before a change of more than a file or two, always in Auto-approve, and when work in this conversation's worktree is to be merged.
kind: procedure
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [worktree, land, merge, merge_main, vcs, branch]
sections:
  make: When to have one, and how to make it
  work: Work, specs and commits in it
  land: Landing it in the main tree
  conflicts: When it does not land
---
A worktree is a copy of a root (a repository) on a branch of its own, for this conversation alone. Nothing in it is live: no
service, screen or entity is loaded from it, so a change there cannot break the running server. `vcs` is in the tool
catalog: run it with `run_tool`.

## Make
In Auto-approve edits and commits in a worktree run at once, unjudged and unasked, while each edit of the main tree is judged.
So when the user asks for more than a small change and this conversation has no worktree, offer one in a line, and make it when
they agree or asked for the work to be done alone: `{action: "worktree", root: "<root id>"}`. It is always on a new
branch. `source` with no `file` lists the roots. Work in two repositories takes a worktree of each (mr-moqui and
mr-mantle, say), and they land together. `notInIt` in the answer says that the main tree has changes nobody committed: the
worktree does not have them, so ask the user whether the work needs them.

Stay in the main tree when the user wants to see a change live as you make it, or asked for one small one.

## Work
1. Edit with `propose_edit`, by the same names as ever (`component://...`): they mean the worktree's files now.
2. Run the specs of what you changed with `run_specs`, and fix what fails. The answer names the tree it ran on. Rust code is
   not in the moqui that runs them, which the answer says.
3. Commit with `{action: "commit", root, files, summary}`, small commits that each say what and why.

## Land
1. Bring in what the main tree has committed since: `{action: "merge_main", root}`. Solve a conflict in the worktree.
2. Commit everything, then run the specs once more: the user is shown only the runs on exactly the files that land, and
   any later change makes them count for nothing.
3. `{action: "land", summary: "<what this brings>"}`, with no `root`. The user sees the whole change, the specs and what
   goes live at once, and decides, in Auto-approve too. It makes a merge commit in each main tree and pushes nothing.
4. The worktree stays for more work in this conversation; begin that with `merge_main`.

Say before you land when an entity file is in it: the database changes at once, and taking the landing back does not undo that.

## Conflicts
- `uncommitted`: commit it, or take it back, and run the specs again.
- `conflict`: nothing was changed. `merge_main`, solve each file with `propose_edit` so that no `<<<<<<<`, `=======` or
  `>>>>>>>` line stays, commit those files by name, run the specs, and land.
- `in_the_way`, `in_progress` or `no_branch` in a main tree: those are the user's own changes there. Tell them
  which files, and let them commit or take them back. Never do it for them.
- `moved`: someone committed while the card waited. Look at what came (`vcs` log), and land again.
- `too_many`: more files than a card can name. Say so, and divide the work.
- Only a part landed: what landed stays. Tell the user which, and why the rest did not.
