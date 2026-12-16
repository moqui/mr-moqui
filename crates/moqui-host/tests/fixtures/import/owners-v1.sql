-- Synthetic documents with frozen ownership evidence. Two roles straddle the snapshot instant.
INSERT INTO party_role (party_id,role_type_id) VALUES ('PROOF_ORG','OrgInternal'), ('PROOF_OTHER','OrgInternal');
INSERT INTO facility (facility_id,owner_party_id) VALUES ('PROOF_WH','PROOF_ORG');
INSERT INTO time_period (time_period_id,party_id,time_period_type_id,from_date,thru_date) VALUES ('PROOF_FY','PROOF_ORG','FiscalYear','2024-01-01','2024-12-31');
INSERT INTO product_store (product_store_id,organization_party_id) VALUES ('PROOF_STORE','PROOF_ORG');
INSERT INTO asset (asset_id,owner_party_id,facility_id) VALUES ('PROOF_ASSET','PROOF_ORG','PROOF_WH');
INSERT INTO work_effort (work_effort_id,work_effort_type_enum_id,owner_party_id) VALUES ('PROOF_PROJECT','WetProject','PROOF_ORG');
INSERT INTO work_effort_party (work_effort_id,party_id,role_type_id,from_date,thru_date) VALUES
('PROOF_PROJECT','PROOF_ORG','Vendor','2024-01-01','2024-03-01'), ('PROOF_PROJECT','PROOF_OTHER','Vendor','2024-03-01',NULL);
INSERT INTO request (request_id,product_store_id,request_type_enum_id) VALUES
('PROOF_REQ','PROOF_STORE',NULL), ('PROOF_HR','PROOF_STORE','RqtHrCase');
INSERT INTO request_party (request_id,party_id,role_type_id,from_date) VALUES ('PROOF_REQ','PROOF_ORG','OrgInternal','2024-01-01');
INSERT INTO requirement (requirement_id,facility_id) VALUES ('PROOF_NEED','PROOF_WH');
INSERT INTO budget (budget_id,time_period_id) VALUES ('PROOF_PLAN','PROOF_FY');
INSERT INTO budget_item (budget_id,budget_item_seq_id,amount) VALUES ('PROOF_PLAN','01',42);
INSERT INTO tax_statement (tax_statement_id,time_period_id,party_id) VALUES ('PROOF_TAX','PROOF_FY','PROOF_EXTERNAL');
INSERT INTO return_header (return_id,vendor_party_id,customer_party_id) VALUES
('PROOF_SHARED','PROOF_ORG','PROOF_OTHER'), ('PROOF_RMA','PROOF_ORG','PROOF_EXTERNAL');
INSERT INTO return_item (return_id,return_item_seq_id) VALUES ('PROOF_SHARED','01'), ('PROOF_RMA','01');
INSERT INTO asset_receipt (asset_receipt_id,asset_id,quantity_accepted) VALUES ('PROOF_RCPT','PROOF_ASSET',3);
INSERT INTO asset_issuance (asset_issuance_id,asset_id,quantity) VALUES ('PROOF_ISSUE','PROOF_ASSET',1);
INSERT INTO asset_detail (asset_detail_id,asset_id,asset_issuance_id,physical_inventory_count_id) VALUES ('PROOF_MOV','PROOF_ASSET','PROOF_ISSUE','PROOF_COUNT');
INSERT INTO physical_inventory (physical_inventory_id,facility_id) VALUES ('PROOF_INV','PROOF_WH');
INSERT INTO physical_inventory_count (physical_inventory_count_id,physical_inventory_id,facility_id) VALUES ('PROOF_COUNT','PROOF_INV','PROOF_WH');
INSERT INTO product_review (product_review_id,product_store_id) VALUES ('PROOF_REVIEW','PROOF_STORE');
