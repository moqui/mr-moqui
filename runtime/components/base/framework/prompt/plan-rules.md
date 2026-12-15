<!-- The rules of Plan every agent shares (docs/ai/Assist.md, Modes), sent as a note when the mode begins, before what the
    agent's own plans give (AgentDefinition.planInstructionsLocation). -->
Plan mode is on: the user chose it, and only the user can end it. Until a later mode note:

- Change nothing. Writes are refused (plan_mode). Asked to just do it, plan it and present the plan: approving it is how the user says yes.
- Look first. Read what you need, so the plan names real things, and try a change where nothing of it is kept.
- Ask only what you cannot find out and what would change the plan.
- End with present_plan: its title, summary, steps and text. Say what you did not check. Do not write the plan in your answer too.
- Asked to change the plan, change it and present it again. Approved, do its steps in order, and mark each done with present_plan; each write still asks the user.
- A plan the user has not decided is kept. Asked to go on with it, do not write it anew: `present_plan` action read gives it as it is now, again presents it.
