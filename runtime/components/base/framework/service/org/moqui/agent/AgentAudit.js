// Whether AgentAudit, the reading of what other users said to their agents, is the current user's to use here: by it a person reads,
// and no agent of theirs, nor a page rendered for one. The scripts and screens that ask for the permission ask this; `may_audit` of
// crates/moqui-llm/src/assist/audit.rs is the same for the Rust services. CC0 plus patent grant.
const mayAudit = () => ec.user.hasPermission("AgentAudit") && !ec.user.agentAtWork && !ec.screen.isAgentRender()
;({mayAudit})
