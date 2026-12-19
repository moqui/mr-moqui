-- The seller's general price, two later tiers, a customer's own price and a supplier's, each at its own precedence.
-- A price the rules refuse would fail the run, so those cases are the importer's own tests.
INSERT INTO party_role (party_id, role_type_id)
VALUES ('PROOF_ORG','OrgInternal'), ('PROOF_SUPPLIER','Supplier');
INSERT INTO product_store (product_store_id, organization_party_id) VALUES ('PROOF_STORE','PROOF_ORG');
INSERT INTO agreement (agreement_id, organization_party_id) VALUES ('PROOF_AGR','PROOF_ORG');
INSERT INTO agreement_item (agreement_id, agreement_item_seq_id) VALUES ('PROOF_AGR','01');
INSERT INTO enumeration (enum_id, enum_type_id)
VALUES ('PptCurrent','ProductPriceType'), ('PppPurchase','ProductPricePurpose');
INSERT INTO uom (uom_id, uom_type_enum_id) VALUES ('USD','UT_CURRENCY_MEASURE'), ('OTH_ea','UT_OTHER_MEASURE');
INSERT INTO product_price_modify (price_modify_id, service_register_id, sequence_num, last_updated_stamp)
VALUES ('PROOF_RULE','PROOF_REGISTER',5,'2024-01-01');
INSERT INTO product_price_modify_parameter (price_modify_id, parameter_name, parameter_value, last_updated_stamp)
VALUES ('PROOF_RULE','percent','10','2024-01-01');
INSERT INTO product_price (product_price_id, product_id, product_store_id, vendor_party_id, customer_party_id,
    price_type_enum_id, price_purpose_enum_id, from_date, thru_date, min_quantity, price, price_uom_id,
    quantity_uom_id, last_updated_stamp)
VALUES ('PROOF_FIRST','PROOF_PRODUCT',NULL,'PROOF_ORG',NULL,'PptCurrent','PppPurchase','2024-01-01','2024-02-01',NULL,10.5,'USD',NULL,'2024-01-01'),
       ('PROOF_NEXT','PROOF_PRODUCT',NULL,'PROOF_ORG',NULL,'PptCurrent','PppPurchase','2024-02-01',NULL,0,11,'USD',NULL,'2024-02-01'),
       ('PROOF_TIER','PROOF_PRODUCT',NULL,'PROOF_ORG',NULL,'PptCurrent','PppPurchase','2024-02-01',NULL,10,9.25,'USD',NULL,'2024-02-01'),
       ('PROOF_OWN','PROOF_PRODUCT','PROOF_STORE','PROOF_ORG','PROOF_CUSTOMER','PptCurrent','PppPurchase','2024-01-01',NULL,NULL,8,'USD',NULL,'2024-01-01'),
       ('PROOF_BOUGHT','PROOF_PRODUCT',NULL,'PROOF_SUPPLIER','PROOF_ORG','PptCurrent','PppPurchase','2024-01-01',NULL,NULL,4,'USD','OTH_ea','2024-01-01');
UPDATE product_price SET agreement_id='PROOF_AGR', agreement_item_seq_id='01' WHERE product_price_id='PROOF_OWN';
