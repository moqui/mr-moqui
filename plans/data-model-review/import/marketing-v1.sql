INSERT INTO marketing_campaign (marketing_campaign_id, campaign_name, status_id)
VALUES ('PROOF_CAMPAIGN', 'Proof campaign', 'MKTG_CAMP_PLANNED');
INSERT INTO marketing_campaign_party (marketing_campaign_id, party_id, role_type_id, from_date)
VALUES ('PROOF_CAMPAIGN', 'PROOF_ORG', 'MarketingOrganization', '2024-01-01');
INSERT INTO contact_list_party (contact_list_id, party_id, from_date, thru_date, status_id)
VALUES ('PROOF_LIST', 'PROOF_PARTY', '2024-01-01', '2024-02-01', 'CLPT_UNSUBSCRIBED'),
       ('PROOF_LIST', 'PROOF_PARTY', '2024-03-01', NULL, 'CLPT_ACCEPTED');
INSERT INTO market_segment_party (market_segment_id, party_id, role_type_id)
VALUES ('PROOF_SEGMENT', 'PROOF_PARTY', 'Customer');
INSERT INTO tracking_code_visit (tracking_code_id, visit_id, from_date, source_enum_id)
VALUES ('PROOF_CODE', 'PROOF_VISIT', '2024-01-02 01:23:45.123001', 'TKCDSRC_URL_PARAM'),
       ('PROOF_CODE', 'PROOF_VISIT', '2024-01-02 01:23:45.123002', 'TKCDSRC_URL_PARAM');
INSERT INTO contact_list_email (contact_list_id, email_type_enum_id, from_date, thru_date, email_template_id)
VALUES ('PROOF_LIST', 'CONT_SUB_NOT', '2024-01-01', NULL, 'PROOF_TEMPLATE'),
       ('PROOF_LIST', 'CONT_UNSUB_VER', '2024-01-02', '2024-01-03', 'PROOF_VERIFY'),
       ('PROOF_LIST', 'CONT_UNSUB_VER', '2024-01-04', '2024-01-05', NULL);
