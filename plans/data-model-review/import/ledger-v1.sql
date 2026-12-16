-- The ledger postings of no settlement (java-ledger, AssignmentRestart.py --ledger), on their own: an issuance's
-- posting reversed in February (the links are the second pass), an unposted draft that does not balance (imported as it
-- is, and counted in the report), and a bank fee posted by hand with the statement line matched to it. The report gives
-- PROOF_B's January (three transactions, debits 38, credits 33) and February (one, 30 and 30). The importer's own tests
-- cover the transactions that fail.
INSERT INTO party_role (party_id, role_type_id) VALUES ('PROOF_B','OrgInternal');
INSERT INTO gl_account (gl_account_id, account_name)
VALUES ('PROOF_CASH','Checking'), ('PROOF_COGS','Cost of sales'), ('PROOF_FEES','Bank fees'), ('PROOF_STOCK','Inventory');
INSERT INTO payment_method (payment_method_id, owner_party_id, payment_method_type_enum_id)
VALUES ('PROOF_BANK','PROOF_B','PmtBankAccount');
INSERT INTO acctg_trans (acctg_trans_id, acctg_trans_type_enum_id, organization_party_id, transaction_date, is_posted,
                         posted_date, amount_uom_id, reversed_by_acctg_trans_id, reverse_of_acctg_trans_id)
VALUES ('PROOF_DRAFT','AttInternal','PROOF_B','2024-01-21 09:00:00','N',NULL,'USD',NULL,NULL),
       ('PROOF_FEE','AttInternal','PROOF_B','2024-01-31 09:00:00','Y','2024-01-31 09:00:00','USD',NULL,NULL),
       ('PROOF_ISSUED','AttInventoryIssuance','PROOF_B','2024-01-15 09:00:00','Y','2024-01-15 09:00:00','USD','PROOF_UNISSUED',NULL),
       ('PROOF_UNISSUED','AttInventoryIssuance','PROOF_B','2024-02-01 09:00:00','Y','2024-02-01 09:00:00','USD',NULL,'PROOF_ISSUED');
INSERT INTO acctg_trans_entry (acctg_trans_id, acctg_trans_entry_seq_id, debit_credit_flag, amount, gl_account_id,
                               reconcile_status_id)
VALUES ('PROOF_DRAFT','01','D',5,'PROOF_FEES','AterNot'),
       ('PROOF_FEE','01','D',3,'PROOF_FEES','AterNot'), ('PROOF_FEE','02','C',3,'PROOF_CASH','AterNot'),
       ('PROOF_ISSUED','01','D',30,'PROOF_COGS','AterNot'), ('PROOF_ISSUED','02','C',30,'PROOF_STOCK','AterNot'),
       ('PROOF_UNISSUED','01','C',30,'PROOF_COGS','AterNot'), ('PROOF_UNISSUED','02','D',30,'PROOF_STOCK','AterNot');
INSERT INTO payment_method_trans (payment_method_id, fit_id, trans_amount, acctg_trans_id, acctg_trans_entry_seq_id)
VALUES ('PROOF_BANK','FEE-1',-3,'PROOF_FEE','02');
