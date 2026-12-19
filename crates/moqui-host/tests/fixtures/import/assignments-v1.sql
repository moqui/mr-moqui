-- Synthetic Java assignment history for work and asset import version 1.
-- Apply only to empty tables from the frozen Java schema.
INSERT INTO work_effort (work_effort_id,work_effort_type_enum_id,last_updated_stamp)
    VALUES ('PROOF_JOB','WetTask','2024-05-01'),
           ('PROOF_INSTANCE','WetTask','2024-05-01'),
           ('PROOF_OTHER','WetTask','2024-05-01');

INSERT INTO work_effort_assoc (work_effort_id,to_work_effort_id,work_effort_assoc_type_enum_id,from_date,last_updated_stamp)
    VALUES ('PROOF_JOB','PROOF_OTHER','WeatDependsOn','2024-01-01','2024-05-01'),
           ('PROOF_JOB','PROOF_INSTANCE','WeatRecurrenceInstance','2024-01-02','2024-05-01');

INSERT INTO work_effort_party (work_effort_id,party_id,role_type_id,from_date,thru_date,last_updated_stamp)
    VALUES ('PROOF_JOB','PROOF_PARTY','Assignee','2024-01-01','2024-02-01','2024-05-01'),
           ('PROOF_JOB','PROOF_PARTY','Assignee','2024-03-01',null,'2024-05-01');

INSERT INTO work_effort_product (work_effort_id,product_id,from_date,type_enum_id,last_updated_stamp)
    VALUES ('PROOF_JOB','PROOF_PRODUCT','2024-01-01','WeptProduce','2024-05-01'),
           ('PROOF_JOB','PROOF_PRODUCT','2024-01-02','WeptConsume','2024-05-01');

INSERT INTO work_effort_contact_mech (work_effort_id,contact_mech_id,contact_mech_purpose_id,from_date,last_updated_stamp)
    VALUES ('PROOF_JOB','PROOF_EMAIL','EmailPrimary','2024-01-01','2024-05-01');

INSERT INTO work_effort_asset_assign (work_effort_id,asset_id,from_date,last_updated_stamp)
    VALUES ('PROOF_JOB','PROOF_ASSET','2024-01-01','2024-05-01');

INSERT INTO asset_party_assignment (asset_id,party_id,role_type_id,from_date,last_updated_stamp)
    VALUES ('PROOF_ASSET','PROOF_PARTY','Custodian','2024-01-01','2024-05-01');

INSERT INTO asset_meter (asset_id,reading_date,meter_value,product_meter_id,last_updated_stamp)
    VALUES ('PROOF_ASSET','2024-01-01',2,'PROOF_METER','2024-05-01');

INSERT INTO asset_pool_party (asset_pool_id,party_id,last_updated_stamp)
    VALUES ('PROOF_POOL','PROOF_PARTY','2024-05-01');

INSERT INTO asset_pool_store (asset_pool_id,product_store_id,last_updated_stamp)
    VALUES ('PROOF_POOL','PROOF_STORE','2024-05-01');
