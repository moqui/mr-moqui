-- An organization's posting match rows of each of the six tables (K2): each gets an id from its Java key and keeps the key
-- as fields. A DefaultSettings row that MR installs as well is the installed row when it names the same account; one that
-- names another is refused as installed-mapping-differs, which the importer's own tests cover.
INSERT INTO invoice_type_trans_type (invoice_type_enum_id, organization_party_id, is_payable, acctg_trans_type_enum_id,
    gl_account_id, last_updated_stamp)
VALUES ('InvoiceSales','PROOF_ORG','N','AttSalesInvoice','121000000','2024-01-01'),
       ('InvoiceSales','DefaultSettings','N','AttSalesInvoice','121000000','2024-01-01');
INSERT INTO item_type_gl_account (item_type_enum_id, organization_party_id, direction, gl_account_id, last_updated_stamp)
VALUES ('ItemProduct','PROOF_ORG','O','411000000','2024-01-01'),
       ('ItemProduct','PROOF_ORG','E','411000000','2024-01-01');
INSERT INTO payment_instrument_gl_account (payment_instrument_enum_id, organization_party_id, is_payable, gl_account_id,
    last_updated_stamp)
VALUES ('PiCompanyCheck','PROOF_ORG','E','111100000','2024-01-01');
INSERT INTO payment_type_gl_account (payment_type_enum_id, organization_party_id, is_payable, is_applied, gl_account_id,
    last_updated_stamp)
VALUES ('PtInvoicePayment','PROOF_ORG','Y','Y','212000000','2024-01-01'),
       ('PtInvoicePayment','PROOF_ORG','Y','E','212000000','2024-01-01');
INSERT INTO tax_authority_gl_account (tax_authority_id, organization_party_id, gl_account_id, last_updated_stamp)
VALUES ('PROOF_TAX_AUTH','PROOF_ORG','224000000','2024-01-01');
INSERT INTO variance_reason_gl_account (variance_reason_enum_id, organization_party_id, gl_account_id, last_updated_stamp)
VALUES ('InVrLost','PROOF_ORG','519000000','2024-01-01');
