---
name: dev-delegate
title: Giving work to other agents
description: Use when you would give a task to a worker (delegate_task): separate questions, a wide search, pieces of work to implement, a review of finished work.
kind: procedure
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [delegate, delegate_task, worker, workers, explore, implement, review, subagent]
sections:
  when: When, and when not
  explore: Separate questions and wide searches
  implement: Pieces of work
  review: A review of finished work
---
`dev-explore` and `dev-review` read this conversation's tree, its worktree where it has one, and change nothing. `dev-implement`
writes, in a worktree of its own. Each sees only the task you write.

## When
- **Several questions that do not need each other**, or one that takes reading in many places: a `dev-explore` for each, all in one
  reply, so they work at the same time. Three at once at most.
- **Work that is finished**: one `dev-review`, before you land it or say that it is done.
- **Not** for what a call or two answers, one file you could read, or what you must read anyway to make the change. A worker costs
  more than it saves there. Do not do a task's search yourself as well.

## Explore
Write one question each, with what you know already: names, the component, where to begin. Name a file as the tools do,
`root:path` (`<root>:crates/…`, the root's id being its checkout folder's name) or `component://<component>/<path>`: a
path alone may be in any root. Say what the answer is for and how long it may be. Divide by place or by question, so that
no two read the same files.

What they find comes to you by itself. Go on with what does not need it, else `task_wait`. An answer has **Found**, with
`file:line`, and **Not looked at**: read a place yourself before you change it, and ask again (`task_send`, same task) for what is
missing.

## Implement
For a change with separate pieces, such as one per component. A small piece, or one that needs the others, you do yourself.
- **Small tasks**: one piece each, which its own specs can check.
- **The task** has the goal, the files or component (also in `paths`: no two open tasks share one), the specs to run, and what
  not to touch. It begins at your worktree's last commit: commit yours first (`delegate_task` makes you a worktree if you have
  none).
- **Its answer** names its commits and the specs it ran. Read the change (`vcs` diff with `task`), then `vcs` take (`vcs` is in
  the tool catalog: `run_tool` with name `vcs`). One that
  conflicts: `task_send` it your new head to merge (`vcs` merge_main), or make that part yourself and `vcs` drop it.
- When all are in, run the specs of the whole, and give the whole to a fresh `dev-review` for each batch. Merge the latest
  main (`vcs` merge_main) before you land; the user approves the landing once.

## Review
Write the request in the user's own words, with what they decided since. Nothing of how you made it, what you think of it or
where you are unsure: that would lead the reviewer. The server adds the change itself, from the tree: all that your worktree
changes; with no worktree, the files that this conversation's change sets wrote. What else is not committed there it only names:
tell the user that it was not reviewed, or name those files in the task when the request is about them.

Leave the files alone until the review is in: the reviewer reads them as they are, and would judge half a change.

Read each fault in the code before you act on it: a reviewer errs too. Mend what is so, run the specs, and send the same task one
more message when the mending was more than a line. Tell the user what it found and what you did not mend, with why.
