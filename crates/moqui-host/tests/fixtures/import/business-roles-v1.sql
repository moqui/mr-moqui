INSERT INTO gl_account_category_member (gl_account_id, gl_account_category_id, from_date, amount_percentage)
VALUES ('PROOF_ACCOUNT', 'PROOF_CAT', '2024-01-01', 25);
INSERT INTO tax_authority_party (party_id, tax_authority_id, from_date, party_tax_id, is_exempt, is_nexus)
VALUES ('PROOF_A', 'PROOF_TAX', '2024-01-01', 'SYNTHETIC', 'N', 'Y');
INSERT INTO request_party (request_id, party_id, role_type_id, from_date, thru_date, receive_notifications)
VALUES ('PROOF_CASE', 'PROOF_A', 'Assignee', '2024-01-01', '2024-02-01', 'N'),
       ('PROOF_CASE', 'PROOF_B', 'Assignee', '2024-02-01', '2024-03-01', 'Y'),
       ('PROOF_CASE', 'PROOF_A', 'Assignee', '2024-03-01', NULL, 'Y'),
       ('PROOF_CASE', 'PROOF_A', 'Customer', '2024-01-01', NULL, 'Y');
INSERT INTO requirement_party (requirement_id, party_id, role_type_id, from_date)
VALUES ('PROOF_REQ', 'PROOF_A', 'OrgInternal', '2024-01-01');
INSERT INTO sales_opportunity_party (sales_opportunity_id, party_id, role_type_id, from_date, thru_date)
VALUES ('PROOF_DEAL', 'PROOF_A', 'SalesRepresentative', '2024-01-01', '2024-02-01'),
       ('PROOF_DEAL', 'PROOF_B', 'SalesRepresentative', '2024-02-01', '2024-03-01'),
       ('PROOF_DEAL', 'PROOF_A', 'SalesRepresentative', '2024-03-01', NULL);
