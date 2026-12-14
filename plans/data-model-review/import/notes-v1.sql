-- All six notes share a timestamp, two records share an id. The note identity includes its original table.
INSERT INTO user_account (user_id,party_id) VALUES ('AUTHOR','PROOF_EXTERNAL');
INSERT INTO party_role(party_id,role_type_id) VALUES ('PROOF_ORG','OrgInternal'),('PROOF_EXTERNAL','ClientManager');
INSERT INTO party_note(party_id,note_date,note_text,internal_note,user_id)
VALUES ('PROOF_EXTERNAL','2024-01-01','Party entry','Y','AUTHOR');
INSERT INTO order_header(order_id,currency_uom_id) VALUES ('PROOF_EXTERNAL','USD');
INSERT INTO order_part(order_id,order_part_seq_id,vendor_party_id,customer_party_id)
VALUES ('PROOF_EXTERNAL','01','PROOF_EXTERNAL','PROOF_ORG');
INSERT INTO order_note(order_id,note_date,note_text,internal_note)
VALUES ('PROOF_EXTERNAL','2024-01-01','Supplier entry','N');
INSERT INTO request_note(request_id,note_date,note_text,request_item_seq_id)
VALUES ('PROOF_CASE','2024-01-01','Case entry','01');
INSERT INTO work_effort_note(work_effort_id,note_date,note_text)
VALUES ('PROOF_JOB','2024-01-01','Unknown note');
INSERT INTO facility_note(facility_id,note_date,note_text) VALUES ('PROOF_WH','2024-01-01','Facility entry');
INSERT INTO marketing_campaign_note(marketing_campaign_id,note_date,note_text)
VALUES ('PROOF_CAMPAIGN','2024-01-01','Campaign entry');
INSERT INTO request(request_id,request_type_enum_id) VALUES ('PROOF_CASE','RqtSupport');
INSERT INTO work_effort_party(work_effort_id,party_id,role_type_id,from_date)
VALUES ('PROOF_JOB','PROOF_EXTERNAL','ClientManager','2020-01-01');
INSERT INTO communication_event(communication_event_id,communication_event_type_id,entry_date,body,from_party_id)
VALUES ('PROOF_VISIBLE','Email','2024-01-01','Shared outside','PROOF_EXTERNAL'),
       ('PROOF_HIDDEN','Message','2024-01-01','Shared internal','PROOF_EXTERNAL'),
       ('PROOF_PRIVATE','Phone','2024-01-01','Staff call','PROOF_ORG'),
       ('PROOF_REVIEW','Comment','2024-01-01','Unresolved',NULL),
       ('PROOF_PARTY','Email','2024-01-01','Outside participant','PROOF_ORG');
INSERT INTO request_comm_event(request_id,communication_event_id) VALUES
    ('PROOF_CASE','PROOF_VISIBLE'),('PROOF_CASE','PROOF_HIDDEN'),('PROOF_CASE','PROOF_PRIVATE');
INSERT INTO work_effort_comm_event(work_effort_id,communication_event_id)
VALUES ('PROOF_JOB','PROOF_VISIBLE'),('PROOF_JOB','PROOF_HIDDEN');
INSERT INTO communication_event_party(communication_event_id,party_id,role_type_id)
VALUES ('PROOF_PARTY','PROOF_EXTERNAL','_NA_');
INSERT INTO communication_event_purpose(communication_event_id,purpose_enum_id) VALUES ('PROOF_PRIVATE','CpServiceInternal');
INSERT INTO work_effort(work_effort_id,root_work_effort_id) VALUES ('PROOF_JOB',NULL),('PROOF_TASK','PROOF_JOB');
INSERT INTO request(request_id,request_type_enum_id,root_work_effort_id) VALUES ('PROOF_TASK_REQ','RqtTask','PROOF_JOB');
INSERT INTO communication_event(communication_event_id,communication_event_type_id,entry_date,body,from_party_id,root_comm_event_id)
VALUES ('PROOF_TASK_MAIL','Email','2024-01-01','Proof by participant',NULL,NULL),
       ('PROOF_NO_CONTACT','Email','2024-01-01','No client','PROOF_ORG','PROOF_TASK_MAIL'),
       ('PROOF_COMMENT','Comment','2024-01-01','Staff only','PROOF_EXTERNAL',NULL),
       ('PROOF_REQUEST','Message','2024-01-01','Project request','PROOF_EXTERNAL',NULL);
INSERT INTO work_effort_comm_event(work_effort_id,communication_event_id) VALUES ('PROOF_TASK','PROOF_TASK_MAIL');
INSERT INTO communication_event_party(communication_event_id,party_id,role_type_id) VALUES ('PROOF_TASK_MAIL','PROOF_EXTERNAL','_NA_');
INSERT INTO request_comm_event(request_id,communication_event_id) VALUES ('PROOF_TASK_REQ','PROOF_REQUEST');
