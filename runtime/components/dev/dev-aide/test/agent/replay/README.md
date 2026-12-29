# Recordings of the dev agent's tasks

`dev/<task>-1.jsonl` are the recordings
`moqui test dev-aide --agents --replay runtime/components/dev/dev-aide/test/agent/replay` plays, one per task of
`../dev.agent.js`; `container/` are those of `../container.agent.js`, which need the container engine and its image; and
`workers/`, `review/` and `implement/` those of `../workers.agent.js`, `../review.agent.js` and `../implement.agent.js`, with the
replies of the workers.

**The model replies are hand-authored, not recorded from a model**: each `model` line is a plausible, correct reply of
a small model (the header's `model` is the `local-qwen` example's settings). They carry no `tool` lines, so a replay
notes no drift; the checks of `../dev.agent.js` decide whether a task passes. The tools run live in a replay, so the
three HEMP role skill tasks (`interview-the-expert-user-for-a-story`, `draft-a-screen-outline-from-gap-activities`,
`add-a-data-statement-s-field-to-the-model-with-its-link-and-tag`) load the real `hemp-interview`, `hemp-outline` and
`hemp-data` skills, read the example component's `hemp/` set and write their change sets there, and their checks hold
the files written to the book's rules (the last, a built-for link with its tag in one change set); a live model's run of
them is what tests the skills' wording. A hand-authored reply uses only what an earlier result showed under the
header's model settings: a result past `resultCapChars` is offloaded and only its start is seen, so a story is read with
`outline: true` and then a line range, as the skills say.

Two recordings are a model's: `analyse-a-story-against-the-existing-system-1.jsonl` and
`fix-a-reported-bug-in-a-service-1.jsonl` are passing runs of Claude Opus 5.5, with its `tool` lines, so a replay notes
drift where a live run's ids differ (the conversation's artifact names, the approval's hash) and the checks decide.

To replace a recording with one from a model, run the task live and copy its transcript here as `dev/<task>-1.jsonl`
(`runtime/log/agent-eval/<run>/dev/<task>-<n>.jsonl`).

The lines of `workers/`, `review/`, `implement/` and that bug's recording have the first letter of each word escaped (`\u0053earch`), so that an
agent that is tested here finds none of their words by a search of this repository. A transcript of a spec with `unread: true` is
written so; a hand-written one needs the same.
