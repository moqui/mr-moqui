# Recordings of the dev agent's tasks

`dev/<task>-1.jsonl` are the recordings
`moqui test dev-aide --agents --replay runtime/components/dev/dev-aide/test/agent/replay` plays, one per task of
`../dev.agent.js`.

**The model replies are hand-authored, not recorded from a model**: each `model` line is a plausible, correct reply of
a small model (the header's `model` is the `local-qwen` example's settings). They carry no `tool` lines, so a replay
notes no drift; the checks of `../dev.agent.js` decide whether a task passes. The tools run live in a replay, so the
two HEMP role skill tasks (`interview-the-expert-user-for-a-story`, `draft-a-screen-outline-from-gap-activities`) load
the real `hemp-interview` and `hemp-outline` skills, read the example component's `hemp/` set and write their change
sets there, and their checks hold the files written to the book's rules; a live model's run of them is what tests the
skills' wording.

To replace a recording with one from a model, run the task live and copy its transcript here as `dev/<task>-1.jsonl`
(`runtime/log/agent-eval/<run>/dev/<task>-<n>.jsonl`).
