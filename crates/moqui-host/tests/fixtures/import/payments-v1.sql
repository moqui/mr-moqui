-- Append to invoices-v1.sql. The original application and its reversal remain distinct postings.
INSERT INTO payment_method (payment_method_id,owner_party_id,payment_method_type_enum_id)
VALUES ('PROOF_FROM','PROOF_OTHER','PmtBankAccount'), ('PROOF_TO','PROOF_ORG','PmtBankAccount');
INSERT INTO payment (payment_id,payment_type_enum_id,from_party_id,to_party_id,payment_method_id,to_payment_method_id,
                     amount,amount_uom_id,applied_total,unapplied_total,status_id,reconcile_status_id)
VALUES ('PROOF_PAY','PtInvoicePayment','PROOF_OTHER','PROOF_ORG','PROOF_FROM','PROOF_TO',40,'USD',40,0,'PmntDelivered','PmtrNot');
INSERT INTO payment_application (payment_application_id,payment_id,invoice_id,amount_applied,amount_originally_applied,applied_date)
VALUES ('PROOF_ACTIVE','PROOF_PAY','PROOF_SHARED',40,40,'2024-01-21'),
       ('PROOF_REVERSED','PROOF_PAY','PROOF_SHARED',0,15,'2024-01-20');
INSERT INTO acctg_trans (acctg_trans_id,acctg_trans_type_enum_id,organization_party_id,payment_id,payment_application_id,
                         reversed_by_acctg_trans_id,reverse_of_acctg_trans_id)
VALUES ('PROOF_IN','AttIncomingPayment','PROOF_ORG','PROOF_PAY',NULL,NULL,NULL),
       ('PROOF_OUT','AttOutgoingPayment','PROOF_OTHER','PROOF_PAY',NULL,NULL,NULL),
       ('PROOF_APPLY_IN','AttIncomingPaymentAp','PROOF_ORG','PROOF_PAY','PROOF_ACTIVE',NULL,NULL),
       ('PROOF_APPLY_OUT','AttOutgoingPaymentAp','PROOF_OTHER','PROOF_PAY','PROOF_ACTIVE',NULL,NULL),
       ('PROOF_OLD','AttIncomingPaymentAp','PROOF_ORG','PROOF_PAY','PROOF_REVERSED','PROOF_UNDO',NULL),
       ('PROOF_UNDO','AttIncomingPaymentAp','PROOF_ORG','PROOF_PAY','PROOF_REVERSED',NULL,'PROOF_OLD');
UPDATE acctg_trans SET is_posted='Y', transaction_date='2024-01-21', posted_date='2024-01-21',
    amount_uom_id=CASE WHEN organization_party_id='PROOF_ORG' THEN 'USD' ELSE 'EUR' END, original_currency_uom_id='USD';
INSERT INTO acctg_trans_entry (acctg_trans_id,acctg_trans_entry_seq_id,debit_credit_flag,amount,original_currency_amount,reconcile_status_id)
SELECT acctg_trans_id, seq, flag, original * CASE WHEN organization_party_id='PROOF_ORG' THEN 1 ELSE 0.9 END, original,'AterNot'
FROM (SELECT *, CASE WHEN invoice_id IS NOT NULL THEN 100 WHEN payment_application_id='PROOF_REVERSED' THEN 15 ELSE 40 END original
        FROM acctg_trans) t CROSS JOIN (VALUES ('01','D'), ('02','C')) AS legs(seq,flag);
INSERT INTO payment_method_trans (payment_method_id,fit_id,trans_amount,payment_id,acctg_trans_id,acctg_trans_entry_seq_id)
VALUES ('PROOF_FROM','LINE',-40,'PROOF_PAY','PROOF_OUT','02'),('PROOF_TO','LINE',40,'PROOF_PAY','PROOF_IN','01');
