-- The buyer approved the sent document. Its approval does not identify the user.
INSERT INTO party_role (party_id,role_type_id) VALUES ('PROOF_ORG','OrgInternal'),('PROOF_OTHER','OrgInternal');
INSERT INTO invoice (invoice_id,invoice_type_enum_id,from_party_id,to_party_id,status_id,currency_uom_id,invoice_total,applied_payments_total,unpaid_total)
VALUES ('PROOF_SHARED','InvoiceSales','PROOF_ORG','PROOF_OTHER','InvoiceApproved','USD',100,40,60),
       ('PROOF_BILL','InvoiceSales','PROOF_EXTERNAL','PROOF_ORG','InvoiceReceived','USD',42,0,42);
INSERT INTO invoice_item (invoice_id,invoice_item_seq_id,quantity,amount)
VALUES ('PROOF_SHARED','01',1,100), ('PROOF_BILL','01',1,42);
INSERT INTO invoice_party (invoice_id,party_id,role_type_id) VALUES ('PROOF_SHARED','PROOF_ORG','Vendor');
INSERT INTO entity_audit_log (audit_history_seq_id,changed_entity_name,changed_field_name,pk_primary_value,changed_date,new_value_text)
VALUES ('PROOF_SENT','mantle.account.invoice.Invoice','statusId','PROOF_SHARED','2024-01-01','InvoiceSent');
INSERT INTO acctg_trans (acctg_trans_id,acctg_trans_type_enum_id,invoice_id,organization_party_id)
VALUES ('PROOF_AR','AttSalesInvoice','PROOF_SHARED','PROOF_ORG'),('PROOF_AP','AttPurchaseInvoice','PROOF_SHARED','PROOF_OTHER');
