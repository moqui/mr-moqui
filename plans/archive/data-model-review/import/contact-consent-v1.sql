-- Java's PartyContactMech.allowSolicitation as consent (12 #26). Load after the content fixture (PROOF_ORG) and run
-- --set java-party-contacts, then --set java-contact-consent. PROOF_ORG's email address is refused under two purposes: one
-- withdrawal of PcpMarketingEmail, dated by its first row's change. Its phone is refused: PcpPhone withdrawn. Its postal
-- address's N has no marketing purpose and is left out. The second email's Y is held for review (review-contact-consent):
-- a grant is never made from a flag with no purpose, actor or time.
INSERT INTO contact_mech (contact_mech_id, contact_mech_type_enum_id, info_string)
VALUES ('PROOF_CONSENT_EM1','CmtEmailAddress','refused@proof.example'),
       ('PROOF_CONSENT_EM2','CmtEmailAddress','granted@proof.example'),
       ('PROOF_CONSENT_PH1','CmtTelecomNumber',NULL),
       ('PROOF_CONSENT_PA1','CmtPostalAddress',NULL);
INSERT INTO party_contact_mech (party_id, contact_mech_id, contact_mech_purpose_id, from_date, allow_solicitation,
    last_updated_stamp)
VALUES ('PROOF_ORG','PROOF_CONSENT_EM1','EmailBilling','2024-01-01','N','2024-01-02'),
       ('PROOF_ORG','PROOF_CONSENT_EM1','EmailPrimary','2024-01-01','N','2024-01-03'),
       ('PROOF_ORG','PROOF_CONSENT_PH1','PhoneMobile','2024-01-01','N','2024-01-02'),
       ('PROOF_ORG','PROOF_CONSENT_PA1','PostalPrimary','2024-01-01','N','2024-01-02'),
       ('PROOF_ORG','PROOF_CONSENT_EM2','EmailPrimary','2024-01-01','Y','2024-01-02');
