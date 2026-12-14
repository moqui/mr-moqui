-- Loaded after orders-v1.sql, whose split order has its first part with seller A and keeps its id with seller B.
INSERT INTO party_contact_mech (party_id,contact_mech_id,contact_mech_purpose_id,from_date,last_updated_stamp)
VALUES ('PROOF_CUSTOMER','PROOF_EMAIL','EmailPrimary','2024-01-01 00:00:00.001234','2024-01-01');
INSERT INTO asset (asset_id) VALUES ('PROOF_ASSET');
INSERT INTO asset_meter (asset_id,reading_date,meter_value,last_updated_stamp)
VALUES ('PROOF_ASSET','2024-01-02 10:20:30.5',2,'2024-01-02');
INSERT INTO entity_audit_log (audit_history_seq_id,changed_entity_name,changed_field_name,pk_primary_value,
    pk_secondary_value,pk_rest_combined_value,old_value_text,new_value_text,changed_date,changed_by_user_id,last_updated_stamp)
VALUES ('100001','mantle.party.contact.PartyContactMech','verifyCode','PROOF_CUSTOMER','PROOF_EMAIL',
        'contactMechPurposeId:''EmailPrimary'',fromDate:''1704067200001''',NULL,'123456','2024-01-03','OLD_USER','2024-01-03'),
       ('100002','mantle.party.contact.PartyContactMech','verifyCode','PROOF_CUSTOMER','DELETED',
        'contactMechPurposeId:''EmailPrimary'',fromDate:''1704067200001''','111111','222222','2024-01-03','OLD_USER','2024-01-03'),
       ('100003','mantle.product.maintenance.AssetMeter','meterValue','PROOF_ASSET','2024-01-02 10:20:30.5',
        NULL,'1','2','2024-01-03','OLD_USER','2024-01-03'),
       ('100004','mantle.order.OrderHeader','statusId','PROOF_SPLIT',NULL,NULL,'OrderOpen','OrderPlaced','2024-01-03','OLD_USER','2024-01-03'),
       ('100005','mantle.order.OrderPart','statusId','PROOF_SPLIT','01',NULL,'OrderOpen','OrderPlaced','2024-01-03','OLD_USER','2024-01-03'),
       ('100006','mantle.order.OrderItem','unitAmount','PROOF_SPLIT','0003',NULL,'-5','-10','2024-01-03','OLD_USER','2024-01-03'),
       ('100007','mantle.product.Product','productName','100001',NULL,NULL,'Old','New','2024-01-03','OLD_USER','2024-01-03'),
       ('100008','mantle.product.Product','productName','PROOF_STOCK',NULL,NULL,'Old','New','2024-01-03','OLD_USER','2024-01-03');
INSERT INTO sequence_value_item (seq_name,seq_num) VALUES ('PROOF_AHEAD',200000), ('PROOF_BEHIND',200000), ('PROOF_NEW',150000);
