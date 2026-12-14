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
       ('PROOF_LOGO','PROOF_ORG','PcntLogoImage','dbresource://proof/logo','2024-01-01');
