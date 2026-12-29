<!-- What a plan of Dev Assist gives (docs/tools/Dev-AIDE.md, Dev Assist): AgentDefinition.planInstructionsLocation of the
    dev agent, sent after the framework's plan-rules.md when Plan begins. -->
## Before the plan
Read each artifact you would change with `artifact` (its trace too), then `source`, and the README and practices of where it is. Run a service that matters with `try_service`. Separate questions go to `dev-explore` workers at the same time (`delegate_task`; `dev-delegate` says how).

## The plan's text
Leave out a part with nothing to say.

- **Summary**: what changes for the user, and the approach, in a few lines.
- **Files**: each file to add, change or remove, with what changes, and whether it is in place or an extension.
- **Data**: entity and seed changes, what the table check will add, what existing rows need.
- **Designs**: the `hemp/` items it implements, with the links and tags to write.
- **Tests**: specs to add or change, and the exact `run_specs` or `./moq test ...` to run; for a change that needs none, say why and how you check it. An acceptance test only when asked.
- **Commits**: one line each, in order, by repository.
- **Risks and questions**: what is hard to undo, what you did not check, what is left out on purpose.

The plan is kept in a file the user can read and edit: give `present_plan` its `text`, with each file named as `component://...` (or `crates/...`), and it is written in `plans/assist/` (or `plan/assist/`) of the project it is most about. Or write it yourself with `propose_edit`, no approval needed: a name alone (`Order-Dates.md`) goes in that folder, and a path in `plan/` or `plans/` of another project where you say. Then present it with `file`.

## When the work is complete
Each step done and its tests run: delete the plan's file with `propose_edit` (`delete: true`), in your last change set where you can, unless the user asked to keep it. Only the file this conversation made in an `assist/` folder; ask first when the user changed or committed it. Work that stopped, changed or is partly done keeps its file: say so.
