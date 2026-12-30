// Agent evals (AgentEvalEntities.xml): experiments run a dataset through an agent or a service and score each output;
// live scoring scores a sample of an agent's finished runs. One item or run that fails is logged and the rest go on.
const P='moqui.agent.'
const find=(n,c={})=>ec.entity.find(P+n).condition(c).disableAuthz(),one=(n,c)=>find(n,c).one(),rows=(n,c={},order)=>Array.from((order?find(n,c).orderBy(order):find(n,c)).list())
const {map,toMillis:ms}=ec.resource.script('component://framework/service/org/moqui/ScriptLib.js')
const num=v=>v==null||v===''?null:typeof v=='object'&&v.toNumber?v.toNumber():Number(String(v))
const now=()=>ec.user.nowTimestamp
// The errors a call left, taken off ec.message into the Error thrown, so the writes after it (the catch that marks a
// result failed) are not refused by them; an Error the call threw keeps its own text.
function taken(err){const text=ec.message.hasError()?ec.message.getErrorsString():'';ec.message.clearErrors();return err||new Error(text)}
const call=(n,p)=>{let out;try{out=ec.service.sync().name(n).parameters(p).disableAuthz().call()||{}}catch(err){throw taken(err)}
 if(ec.message.hasError())throw taken();return out}
const create=(n,p)=>call('create#'+P+n,p),update=(n,p)=>call('update#'+P+n,p)
const json=t=>{if(t==null||t==='')return null;if(typeof t!='string')return t;try{return JSON.parse(t)}catch(e){return null}}
const text=v=>v==null?'':typeof v=='string'?v:JSON.stringify(v)
function need(permission){if(!ec.user.userId)throw new Error('Sign in to use evals');if(!ec.user.hasPermission(permission))throw new Error('This needs the '+permission+' permission')}
const TERMINAL={AgrCompleted:1,AgrFailed:1,AgrCanceled:1,AgrRejected:1}
const {mayAudit}=ec.resource.script('component://framework/service/org/moqui/agent/AgentAudit.js')
// the service scorers of the evals themselves; a scorer of another service is AgentAudit's to make (SEC-AI-83)
const SERVICE_SCORERS=['org.moqui.agent.AgentEvalServices.score#ExactMatch','org.moqui.agent.AgentEvalServices.score#Contains','org.moqui.agent.AgentEvalServices.score#CalledTool']
// Whether the current user may make a scorer of `scorer` (a service scorer of another service needs AgentAudit), or
// attach one to an agent: live scoring scores every user's runs of the agent, so an attach needs AgentAudit and is
// written to AgentAuditLog (SEC-AI-83). An agent of who has it may do neither. An error message, or null.
function scorerRefusal(p){const audit=mayAudit()
 if(p.op==='store'){if(p.scorerTypeEnumId==='AgstService'&&!SERVICE_SCORERS.includes(p.serviceName)&&!audit)return ec.l10n.localize('A scorer of a service other than the evals\' own needs the AgentAudit permission');return null}
 if(!audit)return ec.l10n.localize('Live scoring reads every user\'s runs of the agent: attaching a scorer to an agent needs the AgentAudit permission')
 create('AgentAuditLog',{auditorUserId:ec.user.userId,reason:'attached scorer '+p.scorerId+' to agent '+p.agentId+' for live scoring',auditDate:now()});return null}
function checkScorer(p){return{refusal:scorerRefusal(p)}}
// A service an eval names by free text (an experiment's target, a scorer of another service) runs with authorization on
// as the current user, whatever disabled it (the evals' own disableAuthz, a job's), under the System screen they reach
// Evals through; never as the system for whoever named it (SEC-AI-95). With no user (in a job) it is refused.
function asPerson(n,p){let out={}
 try{ec.artifactExecution.runAsUser('component://tools/screen/System.xml',()=>{out=ec.service.sync().name(n).parameters(p).call()||{}})}catch(err){throw taken(err)}
 if(ec.message.hasError())throw taken();return out}
// body() as the experiment's starter: in a job, which has no user, the starter is signed in for it, so the job does what
// the starter's own Check now would; a user calling does it as themselves.
function asStarter(e,body){return asUserId(e.startedByUserId,'experiment '+e.experimentId,body)}
// body() as userId when there is no user (the job), signed in for it; a user calling does it as themselves.
function asUserId(userId,what,body){if(ec.user.userId)return body()
 const u=userId?ec.entity.find('moqui.security.UserAccount').condition({userId}).disableAuthz().one():null
 if(!u||!ec.user.internalLoginUser(u.username)){ec.message.clearErrors();throw new Error('user '+userId+' of '+what+' cannot be signed in')}
 try{return body()}finally{ec.user.logoutLocal()}}
const otherService=s=>s.scorerTypeEnumId==='AgstService'&&!SERVICE_SCORERS.includes(s.serviceName)
// Attach a scorer to an agent (live scoring of every user's runs: AgentAudit, written to AgentAuditLog) or to a dataset
// (its experiments' results). A scorer of another service needs AgentAudit either way. The attach keeps who made it:
// live scoring runs a scorer of another service as them (SEC-AI-95).
function attach(p){need('MONITOR_EVAL');const s=one('AgentScorer',{scorerId:p.scorerId});if(!s)throw new Error('Choose a scorer')
 if(!p.agentId===!p.datasetId)throw new Error(ec.l10n.localize('Attach a scorer to an agent or to a dataset'))
 const refusal=p.agentId?scorerRefusal({op:'attach',scorerId:s.scorerId,agentId:p.agentId})
  :otherService(s)&&!mayAudit()?ec.l10n.localize('A scorer of a service other than the evals\' own needs the AgentAudit permission'):null
 if(refusal)throw new Error(refusal)
 let rate=null;if(p.agentId){rate=num(p.samplingRate)??1;if(!(rate>0&&rate<=1))throw new Error(ec.l10n.localize('Sampling rate is more than 0 and at most 1'))}
 const at=now(),out=create('AgentScorerAttach',{scorerId:s.scorerId,agentId:p.agentId||null,agentDatasetId:p.datasetId||null,samplingRate:rate,fromDate:at,attachedByUserId:ec.user.userId})
 // live scoring reads from the attach on: its state, apart from the attach (a configuration row)
 if(p.agentId)create('AgentScorerAttachState',{attachId:out.attachId,lastScoredDate:at})
 return{attachId:out.attachId}}

// ---- datasets: each change raises versionNum; an item belongs to versions fromVersion..thruVersion (exclusive)
function dataset(id){const d=one('AgentDataset',{agentDatasetId:id});if(!d)throw new Error('Dataset '+id+' is not available');return d}
function bump(d){const v=(num(d.versionNum)||0)+1;update('AgentDataset',{agentDatasetId:d.agentDatasetId,versionNum:v});return v}
function itemsAt(datasetId,version){return rows('AgentDatasetItem',{agentDatasetId:datasetId},'createdDate').filter(i=>(num(i.fromVersion)||0)<=version&&(i.thruVersion==null||num(i.thruVersion)>version))}
// localOnly: its words are of a conversation that keeps to local models, and so does what is done with it
function addItem(p,localOnly){need('MONITOR_EVAL');const d=dataset(p.datasetId);if(!String(p.inputText||'').trim())throw new Error(ec.l10n.localize('Give the input'));const v=bump(d)
 const out=create('AgentDatasetItem',{agentDatasetId:d.agentDatasetId,inputText:p.inputText,groundTruth:p.groundTruth||null,metadataJson:p.metadataJson||null,sourceRunId:p.sourceRunId||null,localOnly:localOnly?'Y':null,fromVersion:v,createdDate:now()});return{itemId:out.itemId,versionNum:v}}
function updateItem(p){need('MONITOR_EVAL');const old=one('AgentDatasetItem',{itemId:p.itemId});if(!old||old.thruVersion!=null)throw new Error(ec.l10n.localize('Item is not current'));const d=dataset(old.agentDatasetId),v=bump(d)
 update('AgentDatasetItem',{itemId:old.itemId,thruVersion:v});const out=create('AgentDatasetItem',{agentDatasetId:d.agentDatasetId,inputText:p.inputText??old.inputText,groundTruth:p.groundTruth??old.groundTruth,metadataJson:p.metadataJson??old.metadataJson,sourceRunId:old.sourceRunId,localOnly:old.localOnly,fromVersion:v,createdDate:now()});return{itemId:out.itemId,versionNum:v}}
function removeItem(p){need('MONITOR_EVAL');const old=one('AgentDatasetItem',{itemId:p.itemId});if(!old||old.thruVersion!=null)throw new Error(ec.l10n.localize('Item is not current'));const v=bump(dataset(old.agentDatasetId));update('AgentDatasetItem',{itemId:old.itemId,thruVersion:v});return{versionNum:v}}

// ---- runs: the user's message and the reply
// the user message of the run, else the conversation's last user message sent by the time the run was submitted
function runInput(runId){let m=rows('AgentMessage',{agentRunId:runId,role:'user'},'messageSeq')[0]
 if(!m){const run=one('AgentRun',{agentRunId:runId}),at=ms(run?.submittedDate)??Infinity;m=run?.conversationId?rows('AgentMessage',{conversationId:run.conversationId,role:'user'},'-messageSeq').find(r=>(ms(r.createdDate)??0)<=at+1000):null}
 if(!m)return'';return rows('AgentMessagePart',{agentMessageId:m.agentMessageId},'partSeq').filter(r=>r.partKindEnumId==='AgpkText'&&r.textValue).map(r=>r.textValue).join('\n')}
function runOutput(run){const r=json(run.resultJson);return r?.text??r?.output??(r&&typeof r=='object'?JSON.stringify(r):run.resultJson)??(run.errorText||'')}
// Whether the current user reads the content of run (its user's message, its reply, a judge's reasons): their own run, or
// with AgentAudit another's, each such read written to AgentAuditLog with why, as get#AgentAuditView and
// get#LlmCallContent do. AgentAdmin or MONITOR_EVAL alone does not show another user's content (SEC-AI-83).
// By AgentAudit a person reads, and no agent of theirs. An agent on a model elsewhere reads none of a conversation that keeps to local ones, and nobody evaluates a private one.
// keepsLocal: a judge of the run keeps to local models as its own calls do.
const standing=run=>call('org.moqui.agent.AgentAdminServices.check#ConversationClosed',{conversationId:run.conversationId,agentRunId:run.agentRunId})
function readsRun(run,why){const me=ec.user.userId;if(!me||!run)return false
 const state=standing(run);if(state.closed||state.isPrivate)return false
 if(run.userId!=null&&run.userId===me)return true
 if(!mayAudit())return false
 create('AgentAuditLog',{auditorUserId:me,targetUserId:run.userId||null,conversationId:run.conversationId||null,agentRunId:run.agentRunId,reason:why,auditDate:now()});return true}
function runReadable(p){return{readable:readsRun(one('AgentRun',{agentRunId:p.runId}),p.reason||'an agent run in Evals')}}
function otherUsers(runId){const run=one('AgentRun',{agentRunId:runId});if(run&&standing(run).isPrivate)return new Error(ec.l10n.localize('The conversation is private, so it is not evaluated'))
 return new Error('Run '+runId+' is another user\'s: its content needs the AgentAudit permission')}
function saveRun(p){need('MONITOR_EVAL');const run=one('AgentRun',{agentRunId:p.runId});if(!run)throw new Error('Run '+p.runId+' is not available')
 if(!readsRun(run,'saved as a dataset item in Evals'))throw otherUsers(run.agentRunId)
 return addItem({datasetId:p.datasetId,inputText:runInput(run.agentRunId),groundTruth:p.groundTruth||(p.useOutput==='Y'?runOutput(run):null),metadataJson:JSON.stringify({agentId:run.agentId,runUserId:run.userId}),sourceRunId:run.agentRunId},standing(run).keepsLocal)}

// ---- scoring
const JUDGE='You grade the output of an AI agent. Read the rubric, the input, the expected answer (if any) and the output. Think about it in reasoning, then give score: a number from 0 (fails the rubric) to 1 (fully meets it).'
function judge(s,c){
 const prompt=['## Rubric',s.rubric||'Is the output correct and helpful for the input?','## Input',c.input,c.groundTruth?'## Expected\n'+c.groundTruth:'','## Output',c.output].filter(Boolean).join('\n\n')
 // the eval-judge feature's model when bound (System › LLM), else config.model, else the default model
 const conf=json(s.configJson)||{},bound=ec.entity.find('moqui.llm.LlmFeatureBinding').condition({featureId:'eval-judge'}).disableAuthz().one()
 const r=ec.llm.complete({system:JUDGE,prompt,feature:bound?'eval-judge':undefined,model:bound?undefined:conf.model,localOnly:!!c.keepsLocal,schemaName:'score',schema:{type:'object',properties:{reasoning:{type:'string'},score:{type:'number'}},required:['reasoning','score'],additionalProperties:false}})
 const j=r.json||json(r.text)||{};return{score:num(j.score),reason:j.reasoning,judgeJson:JSON.stringify(j),cost:num(r.cost)}
}
// What keeps to local models goes to the evals' own scorers and to no other service, whose calls are not held to them.
function noServiceFor(name){if(!SERVICE_SCORERS.includes(name))throw new Error(ec.resource.expand('This keeps to local models, so the service ${name} is not given it','',{name}))}
function scoreOne(s,c){
 if(s.scorerTypeEnumId==='AgstJudge')return judge(s,c)
 if(s.scorerTypeEnumId==='AgstService'){if(c.keepsLocal)noServiceFor(s.serviceName)
  const p={input:c.input,output:c.output,groundTruth:c.groundTruth,runId:c.runId,metadata:json(c.metadataJson),config:json(s.configJson)||{}}
  // a built-in scorer runs as the evals do; any other service as a person (asPerson), never as the system for whoever
  // named it (SEC-AI-83)
  const out=SERVICE_SCORERS.includes(s.serviceName)?call(s.serviceName,p):asPerson(s.serviceName,p)
  return{score:num(out.score),reason:out.reason}}
 return null // a human scorer is scored by a person
}
// Writes an AgentScore per scorer; a scorer that fails writes a score row with its error and the others go on.
function score(scorers,c,source){
 const out=[]
 for(const s of scorers){
  let row={scorerId:s.scorerId,sourceEnumId:source,agentRunId:c.runId||null,experimentId:c.experimentId||null,resultId:c.resultId||null,itemId:c.itemId||null,scoredByUserId:ec.user.userId||null,scoredDate:now()}
  try{const r=scoreOne(s,c);if(!r)continue;if(r.score==null||!Number.isFinite(r.score))throw new Error(ec.l10n.localize('The scorer gave no score'))
   const v=Math.max(0,Math.min(1,r.score)),pass=num(s.passThreshold)??0.5;Object.assign(row,{score:v,passed:v>=pass?'Y':'N',reason:text(r.reason).slice(0,4000)||null,judgeJson:r.judgeJson||null})
  }catch(e){ec.logger.error('Scorer '+s.scorerId+' failed on '+(c.resultId||c.runId)+': '+e);row.errorText=String(e).slice(0,4000)}
  create('AgentScore',row);out.push(row)
 }
 return out
}
const active=a=>(a.thruDate==null||ms(a.thruDate)>ms(now()))&&(a.fromDate==null||ms(a.fromDate)<=ms(now()))
function scorersOf(cond){return rows('AgentScorerAttach',cond).filter(active).map(a=>one('AgentScorer',{scorerId:a.scorerId})).filter(Boolean)}
function scoreRun(p){need('MONITOR_EVAL');const run=one('AgentRun',{agentRunId:p.runId});if(!run)throw new Error('Run '+p.runId+' is not available')
 if(!readsRun(run,'scored in Evals'))throw otherUsers(run.agentRunId)
 const ids=p.scorerId?[p.scorerId]:[],scorers=ids.length?ids.map(id=>one('AgentScorer',{scorerId:id})).filter(Boolean):scorersOf({agentId:run.agentId})
 if(!scorers.length)throw new Error('Choose a scorer, or attach one to agent '+run.agentId)
 const rows_=score(scorers,{runId:run.agentRunId,input:runInput(run.agentRunId),output:runOutput(run),groundTruth:p.groundTruth||null,keepsLocal:standing(run).keepsLocal},'AgssTrace');return{scoredCount:rows_.length}}
function review(p){need('MONITOR_EVAL');const s=one('AgentScorer',{scorerId:p.scorerId});if(!s)throw new Error('Choose a scorer');const v=num(p.score);if(v==null||v<0||v>1)throw new Error(ec.l10n.localize('A score is from 0 to 1'))
 let c={runId:p.runId||null};if(p.resultId){const r=one('AgentExperimentResult',{resultId:p.resultId});if(!r)throw new Error(ec.l10n.localize('Result is not available'));c={runId:r.agentRunId,experimentId:r.experimentId,resultId:r.resultId,itemId:r.itemId}}
 const out=create('AgentScore',Object.assign(c,{scorerId:s.scorerId,sourceEnumId:'AgssReview',score:v,passed:v>=(num(s.passThreshold)??0.5)?'Y':'N',reason:p.reason||null,scoredByUserId:ec.user.userId,scoredDate:now()}))
 if(c.experimentId)summarize(one('AgentExperiment',{experimentId:c.experimentId}));return{scoreId:out.scoreId}}

// ---- experiments
function start(p){
 need('MONITOR_EVAL_RUN');const d=dataset(p.datasetId),version=num(d.versionNum)||0,items=itemsAt(d.agentDatasetId,version),trials=Math.max(1,Math.min(10,Number(p.trials)||1))
 const agentId=p.serviceName?null:(p.agentId||d.agentId);if(!agentId&&!p.serviceName)throw new Error(ec.l10n.localize('Choose an agent or a service to run'))
 if(agentId&&!one('AgentDefinition',{agentId}))throw new Error('Agent '+agentId+' is not available')
 if(!items.length)throw new Error(ec.l10n.localize('The dataset has no items'));if(items.length*trials>200)throw new Error(ec.l10n.localize('An experiment runs at most 200 items × trials'))
 const e=create('AgentExperiment',{experimentName:p.experimentName||d.datasetName+' v'+version,agentDatasetId:d.agentDatasetId,datasetVersion:version,agentId,serviceName:p.serviceName||null,trials,statusId:'EvRunning',startedByUserId:ec.user.userId,startedDate:now(),resultCount:items.length*trials,doneCount:0,failedCount:0,comments:p.notes||null})
 for(const item of items)for(let t=1;t<=trials;t++){
  const r=create('AgentExperimentResult',{experimentId:e.experimentId,itemId:item.itemId,trialNum:t,statusId:'AerPending'})
  if(!agentId)continue
  // agent runs start now, as this user (a job run needs AgentUse and AgentAdmin); the job reads them as they end. An
  // item's text may be another user's (a saved run), so its agent's policy approves no write unless the starter said
  // policyWrites=Y: the run is asked without approval.policy, and a write it needs a person for is refused (SEC-AI-96)
  try{const runId=call('org.moqui.agent.AgentServices.start#AgentRun',{agentId,messageText:item.inputText,surface:'job',clientCaps:p.policyWrites==='Y'?null:'screen',localOnly:item.localOnly==='Y'}).runId
   update('AgentExperimentResult',{resultId:r.resultId,agentRunId:runId,statusId:'AerRunning',startedDate:now()})}
  catch(err){ec.logger.error('Experiment '+e.experimentId+' item '+item.itemId+' did not start: '+err);update('AgentExperimentResult',{resultId:r.resultId,statusId:'AerFailed',errorText:String(err).slice(0,4000),endedDate:now()})}
 }
 const x=one('AgentExperiment',{experimentId:e.experimentId});if(!agentId)advanceOne(x,5);else summarize(x)
 return{experimentId:e.experimentId}
}
function finishResult(e,r,item,output,cost,scorers,run){
 update('AgentExperimentResult',{resultId:r.resultId,outputText:output,cost:cost??null,statusId:'AerScored',endedDate:now()})
 score(scorers,{experimentId:e.experimentId,resultId:r.resultId,itemId:r.itemId,runId:r.agentRunId,input:item?.inputText||'',output,groundTruth:item?.groundTruth,metadataJson:item?.metadataJson,
  keepsLocal:item?.localOnly==='Y'||(!!run&&standing(run).keepsLocal)},'AgssExperiment')
}
// Reads the runs that ended, calls up to serviceLimit service targets, scores, and ends the experiment when all are done.
function advanceOne(e,serviceLimit){
 const scorers=scorersOf({agentDatasetId:e.agentDatasetId});let calls=0
 for(const r of rows('AgentExperimentResult',{experimentId:e.experimentId})){
  if(r.statusId!=='AerRunning'&&r.statusId!=='AerPending')continue
  const item=one('AgentDatasetItem',{itemId:r.itemId})
  try{
   if(r.agentRunId){const run=one('AgentRun',{agentRunId:r.agentRunId});if(!run||!TERMINAL[run.statusId])continue
    if(run.statusId!=='AgrCompleted'){update('AgentExperimentResult',{resultId:r.resultId,statusId:'AerFailed',errorText:(run.statusId+': '+(run.errorText||run.statusReason||'')).slice(0,4000),cost:num(run.cost),endedDate:now()});continue}
    finishResult(e,r,item,runOutput(run),num(run.cost),scorers,run)
   }else if(e.serviceName&&r.statusId==='AerPending'){if(item?.localOnly==='Y')noServiceFor(e.serviceName);if(calls++>=serviceLimit)continue
    update('AgentExperimentResult',{resultId:r.resultId,statusId:'AerRunning',startedDate:now()})
    const out=asPerson(e.serviceName,{input:item?.inputText,metadata:json(item?.metadataJson)})
    finishResult(e,r,item,text(out.output??out.text??out),null,scorers)
   }
  }catch(err){ec.logger.error('Experiment '+e.experimentId+' result '+r.resultId+' failed: '+err);update('AgentExperimentResult',{resultId:r.resultId,statusId:'AerFailed',errorText:String(err).slice(0,4000),endedDate:now()})}
 }
 summarize(one('AgentExperiment',{experimentId:e.experimentId}))
}
function summarize(e){
 const res=rows('AgentExperimentResult',{experimentId:e.experimentId}),scores=rows('AgentScore',{experimentId:e.experimentId}).filter(s=>s.score!=null)
 const done=res.filter(r=>r.statusId==='AerScored').length,failed=res.filter(r=>r.statusId==='AerFailed').length,open=res.length-done-failed
 const mean=scores.length?scores.reduce((a,s)=>a+num(s.score),0)/scores.length:null,pass=scores.length?scores.filter(s=>s.passed==='Y').length/scores.length:null
 const cost=res.reduce((a,r)=>a+(num(r.cost)||0),0),f={experimentId:e.experimentId,doneCount:done,failedCount:failed,meanScore:mean,passRate:pass,cost}
 if(open===0&&e.statusId==='EvRunning')Object.assign(f,{statusId:done?'EvCompleted':'EvFailed',endedDate:now()})
 update('AgentExperiment',f)
}
// The job's each minute (no user: each experiment as its starter), or a user's Check now, which needs MONITOR_EVAL_RUN.
function advance(p){if(ec.user.userId)need('MONITOR_EVAL_RUN')
 const list=p.experimentId?[one('AgentExperiment',{experimentId:p.experimentId})].filter(Boolean):rows('AgentExperiment',{statusId:'EvRunning'})
 for(const e of list){if(e.statusId!=='EvRunning')continue
  if(!ec.user.userId&&!e.startedByUserId){if(ec.cache.getCache('agent.eval.noStarter').putIfAbsent(e.experimentId,true))ec.logger.warn('Experiment '+e.experimentId+' has no startedByUserId: skipped by background advance');continue}
  try{asStarter(e,()=>advanceOne(e,20))}catch(err){ec.logger.error('Experiment '+e.experimentId+' could not advance: '+err)}}
 return{experimentCount:list.length}
}
function cancel(p){need('MONITOR_EVAL_RUN');const e=one('AgentExperiment',{experimentId:p.experimentId});if(!e||e.statusId!=='EvRunning')throw new Error(ec.l10n.localize('Experiment is not running'))
 for(const r of rows('AgentExperimentResult',{experimentId:e.experimentId}))if(r.statusId==='AerPending'||r.statusId==='AerRunning')update('AgentExperimentResult',{resultId:r.resultId,statusId:'AerFailed',errorText:'Canceled',endedDate:now()})
 update('AgentExperiment',{experimentId:e.experimentId,statusId:'EvCanceled',endedDate:now()});return{}}

// ---- live scoring: a stable sample (a hash of the run id) of each attached agent's completed runs
function sampled(runId,rate){let h=2166136261;for(const ch of String(runId)){h^=ch.charCodeAt(0);h=Math.imul(h,16777619)>>>0}return(h%10000)/10000<rate}
// The job's each five minutes, or a user's, which needs MONITOR_EVAL_RUN (judges cost money).
// A scorer of another service runs as the person who attached it (attachedByUserId, an AgentAudit holder), in the job
// signed in for it as an experiment's starter is; one whose attach names no one is not run and its runs wait.
function live(p){if(ec.user.userId)need('MONITOR_EVAL_RUN')
 let scored=0
 for(const a of rows('AgentScorerAttach').filter(a=>a.agentId&&active(a))){
  try{const s=one('AgentScorer',{scorerId:a.scorerId});if(!s||s.scorerTypeEnumId==='AgstHuman')continue
   // said once a process (Evals › Scorers shows it on the attach), not each five minutes
   if(otherService(s)&&!a.attachedByUserId){if(ec.cache.getCache('agent.eval.noAttacher').putIfAbsent(a.attachId,true))ec.logger.error('Live scorer '+s.scorerId+' of attach '+a.attachId+' calls '+s.serviceName+' and its attach names no one to run it as: not run');continue}
   const pass=()=>{let count=0
    const state=one('AgentScorerAttachState',{attachId:a.attachId})
    const rate=num(a.samplingRate)??1,since=state?.lastScoredDate||a.fromDate||now()
    const runs=Array.from(find('AgentRun',{agentId:a.agentId,statusId:'AgrCompleted'}).condition('endedDate','greater',since).orderBy('endedDate').limit(100).list())
    for(const run of runs){if(!sampled(run.agentRunId,rate))continue;const state=standing(run);if(!state.isPrivate){try{score([s],{runId:run.agentRunId,input:runInput(run.agentRunId),output:runOutput(run),keepsLocal:state.keepsLocal},'AgssLive');count++}catch(err){ec.logger.error('Live score of run '+run.agentRunId+' failed: '+err)}}}
    // the pass's mark goes on the attach's state, so the attach row (configuration) is not written
    if(runs.length)call('store#'+P+'AgentScorerAttachState',{attachId:a.attachId,lastScoredDate:runs[runs.length-1].endedDate})
    return count}
   scored+=otherService(s)?asUserId(a.attachedByUserId,'attach '+a.attachId,pass):pass()
  }catch(err){ec.logger.error('Live scoring of attach '+a.attachId+' failed: '+err)}
 }
 return{scoredCount:scored}
}

// ---- built-in service scorers: in input, output, groundTruth, runId, config; out score, reason
const norm=t=>String(t??'').trim().toLowerCase().replace(/\s+/g,' ')
function exactMatch(p){if(!p.groundTruth)return{score:0,reason:'No expected output'};const ok=norm(p.output)===norm(p.groundTruth);return{score:ok?1:0,reason:ok?'Matches the expected output':'Differs from the expected output'}}
// each line of groundTruth (or config.terms) is a phrase the output must contain; the score is the share found
function contains(p){const terms=(p.config?.terms||String(p.groundTruth||'').split('\n')).map(norm).filter(Boolean);if(!terms.length)return{score:0,reason:'No phrases to look for'}
 const out=norm(p.output),missing=terms.filter(t=>!out.includes(t));return{score:(terms.length-missing.length)/terms.length,reason:missing.length?'Missing: '+missing.join('; '):'Contains every phrase'}}
// config.tools (or the lines of groundTruth) are tools the run must have called
function calledTool(p){if(!p.runId)return{score:0,reason:'No run to check'};const want=(p.config?.tools||String(p.groundTruth||'').split('\n')).map(t=>String(t).trim()).filter(Boolean)
 const used=new Set(rows('AgentToolCall',{agentRunId:p.runId}).map(c=>c.toolName));if(!want.length)return{score:used.size?1:0,reason:used.size?'Called '+[...used].join(', '):'Called no tool'}
 const missing=want.filter(t=>!used.has(t));return{score:(want.length-missing.length)/want.length,reason:missing.length?'Did not call '+missing.join(', '):'Called '+want.join(', ')}}

function execute(op,p){return({addItem,updateItem,removeItem,saveRun,scoreRun,runReadable,checkScorer,attach,review,start,advance,cancel,live,exactMatch,contains,calledTool})[op](p)}
;({execute})
