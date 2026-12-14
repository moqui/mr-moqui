-- Whose records these are: a file's organization comes from here and not from the target's rows.
INSERT INTO party (party_id) VALUES ('PROOF_ORG');
INSERT INTO party_role (party_id,role_type_id) VALUES ('PROOF_ORG','OrgInternal');
INSERT INTO facility (facility_id,owner_party_id) VALUES ('PROOF_WH','PROOF_ORG');
INSERT INTO product_store (product_store_id,organization_party_id) VALUES ('PROOF_STORE','PROOF_ORG');
INSERT INTO request (request_id,product_store_id) VALUES ('PROOF_CASE','PROOF_STORE');
INSERT INTO invoice (invoice_id,from_party_id,to_party_id) VALUES ('PROOF_BILL','PROOF_ORG','PROOF_EXTERNAL');
-- The files Java kept in its database, the logo with the version before it.
INSERT INTO db_resource (resource_id,parent_resource_id,filename,is_file,last_updated_stamp)
VALUES ('100','','proof','N','2024-01-01'),
       ('101','100','document','Y','2024-01-02'),
       ('102','100','logo','Y','2024-01-03');
INSERT INTO db_resource_file (resource_id,mime_type,version_name,root_version_name,file_data,last_updated_stamp)
VALUES ('101','text/plain','01','01','a story','2024-01-02'),
       ('102','image/png','02','01','new logo','2024-01-03');
INSERT INTO db_resource_file_history (resource_id,version_name,previous_version_name,version_date,user_id,is_diff,file_data,last_updated_stamp)
VALUES ('101','01',NULL,'2024-01-02',NULL,'N',NULL,'2024-01-02'),
       ('102','01',NULL,'2024-01-01',NULL,'N','old logo','2024-01-03'),
       ('102','02','01','2024-01-03',NULL,'N',NULL,'2024-01-03');
-- Independent Java sequences can give the same ID to unrelated attachments.
INSERT INTO invoice_content (invoice_content_id,invoice_id,content_type_enum_id,content_location,content_date)
VALUES ('SHARED','PROOF_BILL','IctInvoiceDocument','dbresource://proof/sent.pdf','2024-01-01');
INSERT INTO facility_content (facility_content_id,facility_id,content_location,content_date)
VALUES ('SHARED','PROOF_WH','dbresource://proof/map','2024-01-01');
INSERT INTO request_content (request_content_id,request_id,content_type_enum_id,content_location,content_date)
VALUES ('SHARED','PROOF_CASE','RqCntInternal','dbresource://proof/missing','2024-01-01'),
       ('DOC','PROOF_CASE','RqCntDocumentation','dbresource://proof/document','2024-01-02');
INSERT INTO party_content (party_content_id,party_id,party_content_type_enum_id,content_location,content_date)
VALUES ('SHARED','PROOF_ORG','PcntUserDefined','dbresource://proof/scan','2024-01-01'),
       ('PROOF_FACE','PROOF_ORG','PcntFaceImage','https://old.example/face.png','2024-01-01'),
       ('PROOF_LOGO','PROOF_ORG','PcntLogoImage','dbresource://proof/logo','2024-01-01');
