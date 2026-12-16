-- Java's legacy product dimensions (§12 #43) and manufacturing BOM rows (M10, #44). Run java-boms with the owner cutoff
-- 2024-02-01. PROOF_GADGET's height becomes a unit dimension; its shipping weight is the one Java's own unit dimension
-- has already (excluded) and its weight is not (dimension-conflict). PROOF_GADGET is PROOF_ORG's: its BOM is a draft of
-- PROOF_ORG with the line of PROOF_PART (in the part's unit), not the ended line of PROOF_OLD, and fails the line naming
-- the product itself, so the BOM is not complete. PROOF_KIT's components stay kit components. The importer's own tests
-- cover the other reasons.
INSERT INTO party_role (party_id, role_type_id) VALUES ('PROOF_ORG','OrgInternal');
INSERT INTO product (product_id, product_type_enum_id, owner_party_id, amount_uom_id, product_name)
VALUES ('PROOF_GADGET','PtAsset','PROOF_ORG','OTH_ea','Proof gadget'),
       ('PROOF_PART','PtAsset','_NA_','OTH_box',NULL),
       ('PROOF_OLD','PtAsset','_NA_','OTH_ea',NULL),
       ('PROOF_KIT','PtPickAssembly','PROOF_ORG','OTH_ea',NULL);
INSERT INTO product_dimension (product_id, dimension_type_id, value, value_uom_id, last_updated_stamp)
VALUES ('PROOF_GADGET','Height',12,'LEN_in','2024-01-02'),
       ('PROOF_GADGET','ShippingWeight',1.50,'WT_lb','2024-01-02'),
       ('PROOF_GADGET','Weight',1,'WT_lb','2024-01-02');
INSERT INTO product_uom_dimension (product_uom_dimension_id, product_id, uom_dimension_type_id, market_segment_id, value,
    uom_id)
VALUES ('PROOF_UD1','PROOF_GADGET','ShippingWeight',NULL,1.5,'WT_lb'),
       ('PROOF_UD2','PROOF_GADGET','Weight',NULL,2,'WT_lb');
INSERT INTO product_assoc (product_id, to_product_id, product_assoc_type_enum_id, from_date, thru_date, sequence_num,
    quantity, scrap_factor, instruction, last_updated_stamp)
VALUES ('PROOF_GADGET','PROOF_GADGET','PatMfgBom','2024-01-01',NULL,30,1,NULL,NULL,'2024-01-01'),
       ('PROOF_GADGET','PROOF_OLD','PatMfgBom','2023-01-01','2023-12-31',20,1,NULL,NULL,'2023-12-31'),
       ('PROOF_GADGET','PROOF_PART','PatMfgBom','2024-01-01',NULL,10,4,0.05,'Fit the part','2024-01-01'),
       ('PROOF_KIT','PROOF_PART','PatMfgBom','2024-01-01',NULL,10,2,NULL,NULL,'2024-01-01');
