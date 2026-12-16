// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// Assist looks at a screen shared in a call (docs/ai/Assist.md, A shared screen): the call's side of it. The agent's tool
// (moqui-llm call_look.rs) checks who asks, what is shared and how often; here the sharer's page is asked for one
// picture (ask), and everyone in the call is told once it came (looked): by whom it was asked and when. Each is a
// CallAssistLook row. The host's switch is CallCaptions.js setAssistLook, the sharer's is on the stage (CallStage.js).

const LOOK = 'moqui.call.CallAssistLook'
const PARTICIPANT = 'moqui.call.CallParticipant'
/** The looks a page that joins late is told of. */
const TOLD = 5

const find = (entity) => ec.entity.find(entity).disableAuthz()
const one = (entity, fields) => find(entity).condition(fields).one()
const calls = (op, parameters) => ec.resource.script('component://framework/service/org/moqui/call/Calls.js').execute(op, parameters)

function nameOf(userId, displayName) {
  if (displayName) return displayName
  const account = userId ? one('moqui.security.UserAccount', { userId }) : null
  return account ? account.userFullName || account.username || userId : ''
}

/** What everyone is told of a look: whose screen, at whose request, and when (epoch milliseconds). */
function told(row) {
  const sharer = row.callParticipantId ? one(PARTICIPANT, { callParticipantId: row.callParticipantId }) : null
  return { id: row.callAssistLookId, leg: row.callLegId, of: nameOf(sharer?.userId, sharer?.displayName),
    by: nameOf(row.askedByUserId), at: ec.user.timestampMillis(row.takenDate) }
}

/** The last looks of a call, oldest first. */
function taken(callSessionId) {
  const rows = Array.from(find(LOOK).condition('callSessionId', callSessionId).condition('takenDate', '!=', null)
    .orderBy('-takenDate').limit(TOLD).list())
  return rows.reverse().map(told)
}

/** ask#AssistLook: the sharer's page is asked for one picture; its answer names requestId. */
function ask({ callSessionId, callLegId, runId, requestId, askedByUserId }) {
  const leg = one('moqui.call.CallLeg', { callLegId })
  if (!leg || leg.callSessionId !== callSessionId) return {}
  const row = ec.entity.makeValue(LOOK)
  row.setSequencedIdPrimary()
  row.setFields({ callSessionId, callLegId, callParticipantId: leg.callParticipantId, askedByUserId, agentRunId: runId,
    askedDate: ec.user.nowTimestamp }, true, null, null)
  row.create()
  calls('lookFrame', { callSessionId, callLegId, frame: { action: 'ask', leg: callLegId, runId, requestId, by: nameOf(askedByUserId) } })
  return {}
}

/** note#AssistLooked: the picture run `runId` asked for last came; every leg is told. */
function looked({ callSessionId, runId }) {
  const row = find(LOOK).condition({ callSessionId, agentRunId: runId }).orderBy('-askedDate').limit(1).list()[0]
  if (!row || row.takenDate) return {}
  row.set('takenDate', ec.user.nowTimestamp)
  row.update()
  calls('lookFrame', { callSessionId, frame: Object.assign({ action: 'looked' }, told(row)) })
  // and whoever joins later, a guest too, gets the last ones
  calls('lookFrame', { callSessionId, frame: { action: 'looks', looks: taken(callSessionId) } })
  return {}
}

;({ ask, looked, taken })
