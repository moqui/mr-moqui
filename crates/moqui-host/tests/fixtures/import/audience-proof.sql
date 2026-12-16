-- In the disposable source only. Simulate existing MR-only columns, then roll back.
BEGIN;
CREATE TABLE communication_event_record (communication_event_id text, record_entity_name text, record_id text);
CREATE TABLE case_profile (request_id text);
INSERT INTO case_profile VALUES ('PROOF_QUEUE_REQ'),('PROOF_CASE');
INSERT INTO request (request_id,request_type_enum_id) VALUES ('PROOF_QUEUE_REQ','RqtQueue');
CREATE TABLE work_effort_update (communication_event_id text, work_effort_id text, client_visible char(1));
INSERT INTO communication_event(communication_event_id,communication_event_type_id) VALUES
  ('CLIENT_Y','StatusUpdate'),('CLIENT_N','StatusUpdate'),('SHARED','StatusUpdate'),('SHARED_OTHER','StatusUpdate');
INSERT INTO work_effort_update VALUES ('CLIENT_Y','PROOF_JOB','Y'),('CLIENT_N','PROOF_JOB','N'),('SHARED','PROOF_JOB','Y'),('SHARED_OTHER','PROOF_JOB','Y');
INSERT INTO communication_event_record VALUES ('SHARED_OTHER','mantle.request.Request','PROOF_QUEUE_REQ');
INSERT INTO request_comm_event(request_id,communication_event_id) VALUES ('PROOF_CASE','SHARED');
INSERT INTO communication_event(communication_event_id,communication_event_type_id,from_party_id,root_comm_event_id) VALUES ('ROOT_REPLY','Message','PROOF_EXTERNAL','CLIENT_Y');
INSERT INTO party_role(party_id, role_type_id) VALUES ('OUTSIDE','Supplier');
INSERT INTO communication_event(communication_event_id,communication_event_type_id,from_party_id,root_comm_event_id) VALUES ('ROOT_HIDE','Email','OUTSIDE','CLIENT_Y');
-- BACKFILL
DO $proof$
BEGIN
    IF EXISTS(SELECT FROM communication_event WHERE audience_enum_id IS DISTINCT FROM
        CASE WHEN communication_event_id IN ('CLIENT_Y','ROOT_REPLY','PROOF_VISIBLE','PROOF_TASK_MAIL','PROOF_REQUEST','PROOF_PARTY')
          THEN 'RecExternal' ELSE 'RecInternal' END)
      OR EXISTS(SELECT FROM work_effort_update WHERE audience_enum_id IS DISTINCT FROM
        CASE WHEN communication_event_id='CLIENT_Y' THEN 'RecExternal' ELSE 'RecInternal' END)
      OR (SELECT count(*) FROM communication_event WHERE communication_event_id IN ('SHARED','SHARED_OTHER') AND audience_review_code='shared')<>2
      THEN RAISE EXCEPTION 'Existing audience differs from project and case intersection'; END IF;
END $proof$;
ROLLBACK;
