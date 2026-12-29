// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
//
// What the scripts of a person's own chat bridge share (GroupMe.js, IMessage.js, Jmp.js, Sim.js): who disabled it, and the
// recent sign-in a change of its account asks.

/**
 * Whether an administrator disabled bridge (System, Chat Bridges): only an administrator turns it on again. Its owner's own
 * disconnect writes the code "disconnected" first in lastError, and connecting again undoes that.
 */
function disabledByAdmin(bridge) {
  return !!bridge && bridge.statusId === 'CbsDisabled' && !/^disconnected:/.test(String(bridge.lastError || ''))
}

/**
 * Whether the caller signed in or confirmed who they are in the last five minutes (require#RecentAuth, with authorization
 * on: these scripts work with it off, which that service would take for a job). callerAuthzOff: the script's own caller
 * had it off, and answers for the change. A refusal adds the error the page answers by asking and sending again.
 */
function recentAuth(callerAuthzOff) {
  if (callerAuthzOff) return true
  ec.artifactExecution.enableAuthz()
  try {
    return (ec.service.sync().name('org.moqui.sso.RecentAuthServices.require#RecentAuth').call() || {}).recent === true
  } finally {
    ec.artifactExecution.disableAuthz()
  }
}

;({ disabledByAdmin, recentAuth })
