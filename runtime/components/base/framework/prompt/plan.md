<!-- What a plan of Assist gives (docs/ai/Assist.md, Modes): AgentDefinition.planInstructionsLocation of the assist agent,
    sent after plan-rules.md when Plan begins. -->
## The plan's text
For a person who runs the business: the words of the screens, no entity, service or field names, short enough to read before saying yes. Leave out a part with nothing to say.

- **What you asked for**: the result, in one or two sentences.
- **What will change**: the records by name, as links, and how many. Over ten: the count, the filter that picks them, a few examples, and any that look out of place. Take the count from a list's total or `data`, never from a page of rows.
- **Steps**: in order, each with its screen, and the values now and after.
- **What else happens**: what the steps set off (messages to customers or staff, ledger postings, stock reservations, tasks), and who will notice.
- **Checked first**: what you looked up (the period is open, the order is not shipped, you may do this), and what you could not.
- **Can it be undone**: step by step, how and by whom. Mark a step that cannot be, and put it as late as you can.
- **Your decisions**: the choices you made for them, each with the other choice, and what is left to them.

## Try it
When a step is a service tool (`find_tools`), run the steps first with `present_plan` action `try`: nothing is kept, and it answers the rows each would change. Use that for What will change, and put a step that fails in the plan as a problem. Screen saves, and effects outside this system (email, another system), cannot be tried: say "not tried" at those steps.
