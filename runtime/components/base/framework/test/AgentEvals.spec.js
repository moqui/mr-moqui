// Agent evals (AgentEval.js): dataset versions, a service-target experiment scored by the built-in scorers, scoring a run
// and live sampling of an agent's runs, a person's review, and the permission to start experiments. No model calls.
const S='org.moqui.agent.AgentEvalServices.'
const one=(n,p)=>ec.entity.find(n).condition(p).disableAuthz().one(),list=(n,p)=>Array.from(ec.entity.find(n).condition(p).disableAuthz().list())
const num=v=>v==null?null:v.toNumber?v.toNumber():Number(v)
function invoke(n,p){try{const result=call(n,p)||{},error=ec.message.getErrorsString();ec.message.clearErrors();return Object.assign({},result,{error})}catch(e){ec.message.clearErrors();return{error:String(e.message||e)}}}
function asAdmin() {
    assert.ok(ec.user.internalLoginUser("john.doe"))
    ec.artifactExecution.disableAuthz()
}
function adminAudit(on){const was=ec.artifactExecution.disableAuthz();try{const g=ec.entity.makeValue('moqui.security.UserGroupPermission')
   .setFields({userGroupPermissionId:'SEED_UGP_1285',userGroupId:'ADMIN',userPermissionId:'AgentAudit',fromDate:0},true,null,null)
  if(on)g.createOrUpdate();else g.delete()}finally{if(!was)ec.artifactExecution.enableAuthz()}}
spec({setupSpec(){asAdmin()
  // ADMIN has AgentAudit as shipped; here john.doe is an administrator without it
  adminAudit(false)
  call('create#moqui.agent.AgentDefinition',{agentId:'EVAL_T_AGENT',agentName:'Eval test agent',surfaces:'job'})
  call('create#moqui.agent.AgentDataset',{agentDatasetId:'EVAL_T_DS',datasetName:'Eval test',versionNum:0,createdDate:ec.user.nowTimestamp})
  call('create#moqui.security.UserAccount',{userId:'EVAL_T_VIEWER',username:'eval.viewer',userFullName:'Eval viewer',currentPassword:'16ac58bbfa332c1c55bd98b53e60720bfa90d394',passwordHashType:'SHA'})},
 cleanupSpec(){ec.message.clearErrors();asAdmin();adminAudit(true)},
 cleanup(){ec.message.clearErrors();ec.artifactExecution.enableAuthz()}})
let firstItem
feature('items change by version, and an experiment runs the version current when it starts',{
 when(){asAdmin();const a=call(S+'add#DatasetItem',{datasetId:'EVAL_T_DS',inputText:'first',groundTruth:'No expected'}),b=call(S+'add#DatasetItem',{datasetId:'EVAL_T_DS',inputText:'second',groundTruth:'No expected output\nnot there'})
  const c=call(S+'add#DatasetItem',{datasetId:'EVAL_T_DS',inputText:'third'}),removed=call(S+'remove#DatasetItem',{itemId:c.itemId}),edited=call(S+'update#DatasetItem',{itemId:a.itemId,groundTruth:'No expected output'})
  firstItem=edited.itemId;return{a,edited,removed,old:one('moqui.agent.AgentDatasetItem',{itemId:a.itemId}),ds:one('moqui.agent.AgentDataset',{agentDatasetId:'EVAL_T_DS'})}},
 then({a,edited,removed,old,ds}){removed.versionNum==4;edited.versionNum==5;num(old.thruVersion)==5;edited.itemId!=a.itemId;num(ds.versionNum)==5},
})
feature('a service-target experiment scores each output with the dataset scorers and ends with its mean and pass rate',{
 when(){asAdmin();for(const scorerId of ['CONTAINS','EXACT_MATCH'])call('create#moqui.agent.AgentScorerAttach',{scorerId,agentDatasetId:'EVAL_T_DS',fromDate:'2000-01-01T00:00:00Z'})
  // score#ExactMatch with no groundTruth answers {score:0, reason:'No expected output'}: a fixed output to score
  const started=call(S+'start#Experiment',{datasetId:'EVAL_T_DS',serviceName:S+'score#ExactMatch',trials:1}),e=one('moqui.agent.AgentExperiment',{experimentId:started.experimentId})
  return{e,results:list('moqui.agent.AgentExperimentResult',{experimentId:e.experimentId}),scores:list('moqui.agent.AgentScore',{experimentId:e.experimentId})}},
 then({e,results,scores}){e.statusId=='EvCompleted';num(e.datasetVersion)==5;results.length==2;results.every(r=>r.statusId==='AerScored'&&r.outputText.includes('No expected output'))
  scores.length==4;scores.every(s=>s.sourceEnumId==='AgssExperiment'&&s.errorText==null);scores.filter(s=>s.scorerId==='CONTAINS').map(s=>num(s.score)).sort().join()=='0.5,1';num(e.passRate)==0.25;Math.abs(num(e.meanScore)-0.375)<1e-9},
})
let runId
feature('a run is scored on its reply and tool calls, and live scoring samples the attached agent once',{
 when(){asAdmin();runId=call('create#moqui.agent.AgentRun',{agentId:'EVAL_T_AGENT',userId:ec.user.userId,statusId:'AgrCompleted',submittedDate:'2026-01-01T00:00:00Z',endedDate:new Date(Date.now()-1000).toISOString(),resultJson:JSON.stringify({text:'The order ships Tuesday.'})}).agentRunId
  const m=call('create#moqui.agent.AgentMessage',{conversationId:'EVAL_T_CONV',messageSeq:1,agentRunId:runId,role:'user',createdDate:ec.user.nowTimestamp})
  call('create#moqui.agent.AgentMessagePart',{agentMessageId:m.agentMessageId,partSeq:1,partKindEnumId:'AgpkText',textValue:'When does it ship?'})
  call('create#moqui.agent.AgentToolCall',{agentRunId:runId,stepSeq:1,toolName:'find_order'})
  const scored=call(S+'score#Run',{runId,scorerId:'CALLED_TOOL',groundTruth:'find_order\nship_order'})
  const attachId=call('create#moqui.agent.AgentScorerAttach',{scorerId:'CONTAINS',agentId:'EVAL_T_AGENT',samplingRate:1,fromDate:'2000-01-01T00:00:00Z'}).attachId
  call('create#moqui.agent.AgentScorerAttachState',{attachId,lastScoredDate:'2026-01-01T00:00:00Z'})
  const live1=call(S+'score#LiveRuns',{}),live2=call(S+'score#LiveRuns',{}),saved=call(S+'save#RunAsDatasetItem',{runId,datasetId:'EVAL_T_DS',useOutput:'Y'})
  return{scored,live1,live2,scores:list('moqui.agent.AgentScore',{agentRunId:runId}),item:one('moqui.agent.AgentDatasetItem',{itemId:saved.itemId})}},
 then({scored,live1,live2,scores,item}){scored.scoredCount==1;live1.scoredCount==1;live2.scoredCount==0
  const tool=scores.find(s=>s.sourceEnumId==='AgssTrace');num(tool.score)==0.5;tool.reason.includes('ship_order');scores.some(s=>s.sourceEnumId==='AgssLive')
  item.inputText=='When does it ship?';item.groundTruth=='The order ships Tuesday.';item.sourceRunId==runId},
})
feature('a person reviews a result, and starting an experiment needs MONITOR_EVAL_RUN',{
 when(){asAdmin();const e=list('moqui.agent.AgentExperiment',{agentDatasetId:'EVAL_T_DS'})[0],r=list('moqui.agent.AgentExperimentResult',{experimentId:e.experimentId})[0]
  const bad=invoke(S+'record#ReviewScore',{scorerId:'HUMAN_REVIEW',resultId:r.resultId,score:2}),ok=call(S+'record#ReviewScore',{scorerId:'HUMAN_REVIEW',resultId:r.resultId,score:1,reason:'Fine'})
  login('eval.viewer');ec.artifactExecution.disableAuthz();let denied;try{denied=invoke(S+'start#Experiment',{datasetId:'EVAL_T_DS',serviceName:S+'score#ExactMatch'})}finally{asAdmin()}
  return{bad,score:one('moqui.agent.AgentScore',{scoreId:ok.scoreId}),denied,after:one('moqui.agent.AgentExperiment',{experimentId:e.experimentId})}},
 then({bad,score,denied,after}){bad.error.includes('0 to 1');score.sourceEnumId=='AgssReview';score.passed=='Y';denied.error.includes('MONITOR_EVAL_RUN');num(after.meanScore)==0.5},
})
// SEC-AI-83: another user's run is read (listed with its message and reply, saved as an item, scored) only with
// AgentAudit, and each such read is written to AgentAuditLog; MONITOR_EVAL alone reads the evaluator's own runs
feature("another user's run is read only with AgentAudit, and the read is logged",{
 when(){asAdmin()
  const theirs=call('create#moqui.agent.AgentRun',{agentId:'EVAL_T_AGENT',userId:'EVAL_T_VIEWER',statusId:'AgrCompleted',submittedDate:'2026-01-02T00:00:00Z',resultJson:JSON.stringify({text:'Their private reply'})}).agentRunId
  call('create#moqui.agent.AgentMessage',{conversationId:'EVAL_T_CONV2',messageSeq:1,agentRunId:theirs,role:'user',createdDate:ec.user.nowTimestamp})
  call('create#moqui.security.UserAccount',{userId:'EVAL_T_AUDITOR',username:'eval.auditor',userFullName:'Eval auditor',currentPassword:'16ac58bbfa332c1c55bd98b53e60720bfa90d394',passwordHashType:'SHA'})
  call('create#moqui.security.UserGroup',{userGroupId:'EVAL_T_AUDIT',description:'Eval auditors'})
  call('create#moqui.security.UserGroupPermission',{userGroupId:'EVAL_T_AUDIT',userPermissionId:'AgentAudit',fromDate:'2000-01-01T00:00:00Z'})
  call('create#moqui.security.UserGroupMember',{userGroupId:'EVAL_T_AUDIT',userId:'EVAL_T_AUDITOR',fromDate:'2000-01-01T00:00:00Z'})
  const reads=(id)=>call(S+'check#RunReadable',{runId:id,reason:'spec'}).readable
  const own=reads(runId),other=reads(theirs),saved=invoke(S+'save#RunAsDatasetItem',{runId:theirs,datasetId:'EVAL_T_DS',useOutput:'Y'}),scored=invoke(S+'score#Run',{runId:theirs,scorerId:'CONTAINS'})
  const before=list('moqui.agent.AgentAuditLog',{agentRunId:theirs}).length
  login('eval.auditor');ec.artifactExecution.disableAuthz();let audited;try{audited=reads(theirs)}finally{asAdmin()}
  return{own,other,saved,scored,before,logs:list('moqui.agent.AgentAuditLog',{agentRunId:theirs}),ownLogs:list('moqui.agent.AgentAuditLog',{agentRunId:runId}).length,audited}},
 then({own,other,saved,scored,before,logs,ownLogs,audited}){own===true;other===false;saved.error.includes('AgentAudit');scored.error.includes('AgentAudit');before==0;ownLogs==0
  audited===true;logs.length==1;logs[0].auditorUserId=='EVAL_T_AUDITOR';logs[0].targetUserId=='EVAL_T_VIEWER';logs[0].reason=='spec'},
})
// a private conversation (docs/ai/Assist.md) is evaluated by nobody, its own user and a live scorer among them
feature('a run of a private conversation is not read, saved or scored',{
 when(){asAdmin();call('create#moqui.agent.AgentConversation',{conversationId:'EVAL_T_PRIV',agentId:'EVAL_T_AGENT',userId:ec.user.userId,isPrivate:'Y'})
  const id=call('create#moqui.agent.AgentRun',{agentId:'EVAL_T_AGENT',conversationId:'EVAL_T_PRIV',userId:ec.user.userId,statusId:'AgrCompleted',submittedDate:'2026-01-03T00:00:00Z',endedDate:ec.user.nowTimestamp,resultJson:JSON.stringify({text:'Private reply'})}).agentRunId
  const readable=call(S+'check#RunReadable',{runId:id,reason:'spec'}).readable,saved=invoke(S+'save#RunAsDatasetItem',{runId:id,datasetId:'EVAL_T_DS',useOutput:'Y'}),scored=invoke(S+'score#Run',{runId:id,scorerId:'CONTAINS'})
  call(S+'score#LiveRuns',{});return{readable,saved,scored,scores:list('moqui.agent.AgentScore',{agentRunId:id}).length}},
 then({readable,saved,scored,scores}){readable===false;saved.error.includes('is private');scored.error.includes('is private');scores==0},
})
// a conversation that keeps to local models (docs/ai/Assist.md, Keeping data on site), by its own mark or its agent's setting
feature('an item saved from a run that keeps to local models keeps to them, a changed one too',{
 when(){asAdmin();call('create#moqui.agent.AgentDefinition',{agentId:'EVAL_T_LOCAL',agentName:'Eval local agent',surfaces:'job',localOnly:'Y'})
  const saved=(suffix,agentId,localOnly)=>{const conversationId='EVAL_T_'+suffix;call('create#moqui.agent.AgentConversation',{conversationId,agentId,userId:ec.user.userId,localOnly})
   const id=call('create#moqui.agent.AgentRun',{agentId,conversationId,userId:ec.user.userId,statusId:'AgrCompleted',submittedDate:'2026-01-04T00:00:00Z',resultJson:JSON.stringify({text:'Kept'})}).agentRunId
   const m=call('create#moqui.agent.AgentMessage',{conversationId,messageSeq:1,agentRunId:id,role:'user',createdDate:ec.user.nowTimestamp})
   call('create#moqui.agent.AgentMessagePart',{agentMessageId:m.agentMessageId,partSeq:1,partKindEnumId:'AgpkText',textValue:'Kept here'})
   return call(S+'save#RunAsDatasetItem',{runId:id,datasetId:'EVAL_T_LDS'}).itemId}
  call('create#moqui.agent.AgentDataset',{agentDatasetId:'EVAL_T_LDS',datasetName:'Eval local test',versionNum:0,createdDate:ec.user.nowTimestamp})
  const marks=[saved('OPEN','EVAL_T_AGENT',null),saved('HELD','EVAL_T_AGENT','Y'),saved('SET','EVAL_T_LOCAL',null)],changed=call(S+'update#DatasetItem',{itemId:marks[2],groundTruth:'Kept'}).itemId
  const keeps=(conversationId)=>call('org.moqui.agent.AgentAdminServices.check#ConversationClosed',{conversationId}).keepsLocal
  return{marks:[...marks,changed].map(itemId=>one('moqui.agent.AgentDatasetItem',{itemId}).localOnly??'N').join(''),keeps:['EVAL_T_OPEN','EVAL_T_HELD','EVAL_T_SET'].map(keeps)}},
 then({marks,keeps}){marks=='NYYY';keeps.join()=='false,true,true'},
})
// the evals' own scorers take what keeps to local models; another service, as a target or a scorer, is not given it, and
// the row says why while the other items go on
feature('an experiment on a service leaves out the items that keep to local models, with the reason in their rows',{
 when(){asAdmin();const add=(agentDatasetId,inputText,localOnly)=>call('create#moqui.agent.AgentDatasetItem',{agentDatasetId,inputText,groundTruth:'x',localOnly,fromVersion:0,createdDate:ec.user.nowTimestamp}).itemId
  call('create#moqui.agent.AgentDataset',{agentDatasetId:'EVAL_T_SDS',datasetName:'Eval service test',versionNum:0,createdDate:ec.user.nowTimestamp})
  call('create#moqui.agent.AgentScorer',{scorerId:'EVAL_T_NOOP',scorerName:'A service of another kind',scorerTypeEnumId:'AgstService',serviceName:'org.moqui.impl.BasicServices.noop'})
  for(const scorerId of ['EXACT_MATCH','EVAL_T_NOOP'])call('create#moqui.agent.AgentScorerAttach',{scorerId,agentDatasetId:'EVAL_T_SDS',fromDate:'2000-01-01T00:00:00Z'})
  const open=add('EVAL_T_SDS','open',null),held=add('EVAL_T_SDS','held','Y')
  const run=(serviceName)=>{const {experimentId}=call(S+'start#Experiment',{datasetId:'EVAL_T_SDS',serviceName,trials:1}),of=(n,itemId)=>list(n,{experimentId,itemId})
   return{open:of('moqui.agent.AgentExperimentResult',open)[0],held:of('moqui.agent.AgentExperimentResult',held)[0],heldScores:of('moqui.agent.AgentScore',held)}}
  return{own:run(S+'score#ExactMatch'),other:run('org.moqui.impl.BasicServices.noop')}},
 then({own,other}){own.open.statusId=='AerScored';own.held.statusId=='AerScored'
  own.heldScores.find(s=>s.scorerId==='EXACT_MATCH').errorText==null;own.heldScores.find(s=>s.scorerId==='EVAL_T_NOOP').errorText.includes('keeps to local models')
  other.open.statusId=='AerScored';other.held.statusId=='AerFailed';other.held.errorText.includes('keeps to local models');other.heldScores.length==0},
})
// SEC-AI-83: Evals › Runs (its html render) lists another user's run without its content, the viewer's own with it
feature("Runs lists the content and scores of the viewer's own runs only",{
 when(){asAdmin()
  // a score of another user's run whose reason would tell what the run said
  const theirs=list('moqui.agent.AgentRun',{userId:'EVAL_T_VIEWER'})[0]
  call('create#moqui.agent.AgentScore',{scorerId:'CONTAINS',sourceEnumId:'AgssLive',agentRunId:theirs.agentRunId,score:1,passed:'Y',reason:'Found the secret term',scoredDate:ec.user.nowTimestamp})
  const render=screenTest('apps').render('system/Llm/Evals/Runs',{agentId:'EVAL_T_AGENT',lastStandalone:true},'get')
  return{output:render.output||'',errors:Array.from(render.errorMessages||[])}},
 then({output,errors}){errors.length==0;output.includes('The order ships Tuesday.');!output.includes('Their private reply');output.includes('needs the AgentAudit permission')
  !output.includes('Found the secret term')},
})
// SEC-AI-83: live scoring reads every user's runs of an agent, so attaching a scorer to an agent needs AgentAudit and
// is logged; a service scorer runs a service of the evals' own unless an AgentAudit holder makes another. An agent of one does neither
feature("attaching a live scorer and a scorer of another service need AgentAudit",{
 when(){asAdmin()
  const change=(p)=>call(S+'check#ScorerChange',p).refusal||''
  const attach=change({op:'attach',scorerId:'CONTAINS',agentId:'EVAL_T_AGENT'})
  const other=change({op:'store',scorerTypeEnumId:'AgstService',serviceName:'org.moqui.impl.UserServices.create#UserAccount'})
  const own=change({op:'store',scorerTypeEnumId:'AgstService',serviceName:S+'score#Contains'})
  const judge=change({op:'store',scorerTypeEnumId:'AgstJudge'}),agents={}
  login('eval.auditor');ec.artifactExecution.disableAuthz();let audited,auditedOther;try{audited=change({op:'attach',scorerId:'CONTAINS',agentId:'EVAL_T_AGENT'})
   auditedOther=change({op:'store',scorerTypeEnumId:'AgstService',serviceName:'org.example.Any.score#Thing'})
   withWithheld({tools:['request_create']},()=>{agents.attach=change({op:'attach',scorerId:'CONTAINS',agentId:'EVAL_T_AGENT'})
    agents.other=change({op:'store',scorerTypeEnumId:'AgstService',serviceName:'org.example.Any.score#Thing'})})}finally{asAdmin()}
  adminAudit(true);try{asAdmin();withWithheld({tools:['request_create']},()=>{agents.toDataset=invoke(S+'attach#Scorer',{scorerId:'EVAL_T_NOOP',datasetId:'EVAL_T_DS'}).error})}finally{adminAudit(false);asAdmin()}
  return{attach,other,own,judge,audited,auditedOther,agents,logs:list('moqui.agent.AgentAuditLog',{auditorUserId:'EVAL_T_AUDITOR'}).filter(l=>String(l.reason).includes('live scoring'))}},
 then({attach,other,own,judge,audited,auditedOther,agents,logs}){attach.includes('AgentAudit');other.includes('AgentAudit');own=='';judge==''
  audited=='';auditedOther=='';logs.length==1
  assert.deepEqual(Object.entries(agents).filter(([,why])=>!why.includes('AgentAudit permission')),[])},
})
// SEC-AI-95: a service an experiment names runs with authorization on as its starter, never with it off for whoever named
// it; and Check now (advance#Experiments) needs MONITOR_EVAL_RUN as a start does
feature("an experiment's target service runs with the starter's authorization, and Check now needs MONITOR_EVAL_RUN",{
 when(){asAdmin()
  call('create#moqui.security.UserAccount',{userId:'EVAL_T_RUNNER',username:'eval.runner',userFullName:'Eval runner',currentPassword:'16ac58bbfa332c1c55bd98b53e60720bfa90d394',passwordHashType:'SHA'})
  call('create#moqui.security.UserGroup',{userGroupId:'EVAL_T_RUN',description:'Eval runners'})
  call('create#moqui.security.UserGroupPermission',{userGroupId:'EVAL_T_RUN',userPermissionId:'MONITOR_EVAL_RUN',fromDate:'2000-01-01T00:00:00Z'})
  call('create#moqui.security.UserGroupMember',{userGroupId:'EVAL_T_RUN',userId:'EVAL_T_RUNNER',fromDate:'2000-01-01T00:00:00Z'})
  // the runner may start experiments but may not open System, so a service the evals would call past authorization is refused
  login('eval.runner');ec.artifactExecution.disableAuthz();let started;try{started=call(S+'start#Experiment',{datasetId:'EVAL_T_DS',serviceName:S+'score#ExactMatch',trials:1})}finally{asAdmin()}
  login('eval.viewer');ec.artifactExecution.disableAuthz();let checked;try{checked=invoke(S+'advance#Experiments',{experimentId:started.experimentId})}finally{asAdmin()}
  return{results:list('moqui.agent.AgentExperimentResult',{experimentId:started.experimentId}),checked}},
 then({results,checked}){results.length==3;results.every(r=>r.statusId==='AerFailed'&&r.outputText==null&&r.errorText.includes('not authorized'));checked.error.includes('MONITOR_EVAL_RUN')},
})
// SEC-AI-96: an item's text may be another user's (a saved run, whose owner the item names), so an agent experiment's
// runs are asked without approval.policy, and the agent's policy approves none of their writes, unless policyWrites=Y
feature("an agent experiment's runs have no policy approval unless the starter asks for it",{
 when(){asAdmin()
  const caps=(policyWrites)=>{const started=call(S+'start#Experiment',{datasetId:'EVAL_T_DS',agentId:'EVAL_T_AGENT',trials:1,policyWrites})
   const runs=list('moqui.agent.AgentExperimentResult',{experimentId:started.experimentId}).map(r=>r.agentRunId).filter(Boolean)
   call(S+'cancel#Experiment',{experimentId:started.experimentId})
   const capsTexts=runs.map(runId=>String(ec.entity.find('moqui.agent.AgentRun').condition({agentRunId:runId}).disableAuthz().one()?.capsText??''))
   // the runs end before the next three start: a user's waiting or working runs count toward limits@user-open-runs (4),
   // and in a loaded run these are still open then, so a start of the next batch was refused
   for(const runId of runs)call('org.moqui.agent.AgentServices.cancel#AgentRun',{runId})
   for(let i=0;i<100&&runs.some(runId=>['AgrSubmitted','AgrWorking'].includes(one('moqui.agent.AgentRun',{agentRunId:runId})?.statusId));i++)sleep(100)
   return capsTexts}
  const saved=list('moqui.agent.AgentDatasetItem',{agentDatasetId:'EVAL_T_DS'}).find(i=>i.sourceRunId)
  return{held:caps('N'),allowed:caps('Y'),saved}},
 then({held,allowed,saved}){held.length==3;held.every(c=>!c.includes('approval.policy'));allowed.length==3;allowed.every(c=>c.includes('approval.policy'))
  JSON.parse(saved.metadataJson).runUserId!=null},
})
// SEC-AI-96: a run that does not start fails its result and the experiment ends; the start's error is not left on the
// message to refuse the write that records it, which kept the experiment running for ever
feature("an agent experiment whose runs do not start ends failed",{
 when(){asAdmin()
  call('create#moqui.agent.AgentDefinition',{agentId:'EVAL_T_DRAWER',agentName:'Drawer only',surfaces:'drawer'})
  const started=call(S+'start#Experiment',{datasetId:'EVAL_T_DS',agentId:'EVAL_T_DRAWER',trials:1})
  return{e:one('moqui.agent.AgentExperiment',{experimentId:started.experimentId}),results:list('moqui.agent.AgentExperimentResult',{experimentId:started.experimentId})}},
 then({e,results}){e.statusId=='EvFailed';results.length==3;results.every(r=>r.statusId==='AerFailed'&&r.errorText.includes('does not serve'))},
})
// SEC-AI-95: live scoring in the job (no user) runs a scorer of another service as whoever attached it; one whose attach
// names no one is not run, and its runs wait; and attaching such a scorer to a dataset needs AgentAudit too
feature("live scoring runs another service's scorer as its attacher, and such an attach needs AgentAudit",{
 when(){asAdmin()
  call('create#moqui.agent.AgentScorer',{scorerId:'EVAL_T_OTHER',scorerName:'Another service',scorerTypeEnumId:'AgstService',serviceName:'org.moqui.impl.BasicServices.noop'})
  call('create#moqui.agent.AgentDefinition',{agentId:'EVAL_T_LIVE',agentName:'Live',surfaces:'job'})
  const runId=call('create#moqui.agent.AgentRun',{agentId:'EVAL_T_LIVE',userId:ec.user.userId,statusId:'AgrCompleted',submittedDate:'2026-01-01T00:00:00Z',endedDate:new Date(Date.now()-1000).toISOString(),resultJson:JSON.stringify({text:'Done.'})}).agentRunId
  const attach=(by)=>{const attachId=call('create#moqui.agent.AgentScorerAttach',Object.assign({scorerId:'EVAL_T_OTHER',agentId:'EVAL_T_LIVE',samplingRate:1,fromDate:'2000-01-01T00:00:00Z'},by?{attachedByUserId:by}:{})).attachId
   call('create#moqui.agent.AgentScorerAttachState',{attachId,lastScoredDate:'2026-01-01T00:00:00Z'});return attachId}
  const state=attachId=>one('moqui.agent.AgentScorerAttachState',{attachId})
  const byJohn=attach('EX_JOHN_DOE'),byNobody=attach(null),before=String(state(byNobody).lastScoredDate)
  const stamp=String(one('moqui.agent.AgentScorerAttach',{attachId:byJohn}).lastUpdatedStamp)
  ec.user.logoutLocal();let live;try{live=call(S+'score#LiveRuns',{})}finally{asAdmin()}
  const refused=invoke(S+'attach#Scorer',{scorerId:'EVAL_T_OTHER',datasetId:'EVAL_T_DS'})
  const shown=screenTest('apps').render('system/Llm/Evals/Scorers',{lastStandalone:true},'get').output||''
  return{live,before,stamp,shown,scores:list('moqui.agent.AgentScore',{agentRunId:runId}),john:state(byJohn),nobody:state(byNobody),johnAttach:one('moqui.agent.AgentScorerAttach',{attachId:byJohn}),refused}},
 then({live,before,stamp,shown,scores,john,nobody,johnAttach,refused}){shown.includes('No attacher: not run. Attach it again.');scores.length==1;scores[0].errorText.includes('no score');!scores[0].errorText.includes('not authorized')
  String(john.lastScoredDate)!=before;String(nobody.lastScoredDate)==before;refused.error.includes('AgentAudit')
  // the pass moved the attach's state, not the attach (a configuration row): its stamp is the same
  String(johnAttach.lastUpdatedStamp)==stamp},
})
feature("background advance skips running experiments with no startedByUserId without failing",{
 when(){asAdmin()
  const expId=call('create#moqui.agent.AgentExperiment',{experimentName:'No starter',agentDatasetId:'EVAL_T_DS',datasetVersion:1,statusId:'EvRunning',startedDate:new Date().toISOString()}).experimentId
  ec.user.logoutLocal();let out;try{out=call(S+'advance#Experiments',{experimentId:expId})}finally{asAdmin()}
  const after=one('moqui.agent.AgentExperiment',{experimentId:expId})
  call('update#moqui.agent.AgentExperiment',{experimentId:expId,statusId:'EvCanceled'})
  return{out,after}},
 then({out,after}){out.experimentCount==1;after.statusId=='EvRunning'},
})
