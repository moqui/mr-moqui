-- Seller A owns the first part, but B received the authorization for the whole order.
-- A separate one-seller order exercises the unused header projection on both runs.
INSERT INTO party_role (party_id, role_type_id) VALUES ('PROOF_A','OrgInternal'), ('PROOF_B','OrgInternal');
INSERT INTO uom (uom_id, fraction_digits) VALUES ('USD',2);
INSERT INTO order_header (order_id, display_id, external_id, currency_uom_id, status_id, remaining_sub_total, grand_total)
VALUES ('PROOF_SINGLE','Single','UP-1','USD','OrderOpen',0,0),
       ('PROOF_SPLIT','Customer number','UP-2','USD','OrderPlaced',100,90);
INSERT INTO order_part (order_id, order_part_seq_id, vendor_party_id, customer_party_id, status_id, part_total)
VALUES ('PROOF_SINGLE','01','PROOF_A','PROOF_CUSTOMER','OrderOpen',0),
       ('PROOF_SPLIT','01','PROOF_A','PROOF_CUSTOMER','OrderPlaced',60),
       ('PROOF_SPLIT','02','PROOF_B','PROOF_CUSTOMER','OrderPlaced',40);
INSERT INTO order_item (order_id, order_item_seq_id, order_part_seq_id, item_type_enum_id, product_id, quantity, unit_amount)
VALUES ('PROOF_SPLIT','0001','01','ItemProduct','PROOF_STOCK',1,60),
       ('PROOF_SPLIT','0002','02','ItemProduct','PROOF_STOCK',1,40),
       ('PROOF_SPLIT','0003',NULL,'ItemDiscount',NULL,1,-10);
INSERT INTO order_content (order_content_id, order_id, order_item_seq_id, description, content_date)
VALUES ('PROOF_DOCUMENT','PROOF_SPLIT','0001','For seller A','2024-01-10');
INSERT INTO shipment (shipment_id, from_party_id, to_party_id)
VALUES ('PROOF_SHIP','PROOF_B','PROOF_CUSTOMER');
INSERT INTO shipment_item_source (shipment_item_source_id, shipment_id, product_id, order_id, order_item_seq_id,
                                  status_id, quantity, quantity_not_handled)
VALUES ('PROOF_SRC_A','PROOF_SHIP','PROOF_STOCK','PROOF_SPLIT','0001','SisPending',1,1),
       ('PROOF_SRC_B','PROOF_SHIP','PROOF_STOCK','PROOF_SPLIT','0002','SisPending',1,1);
INSERT INTO payment (payment_id, payment_type_enum_id, order_id, order_part_seq_id, from_party_id, to_party_id,
                     amount, amount_uom_id, applied_total, unapplied_total, status_id, reconcile_status_id, payment_ref_num)
VALUES ('PROOF_SHARED','PtInvoicePayment','PROOF_SPLIT',NULL,'PROOF_CUSTOMER','PROOF_B',30,'USD',0,30,'PmntAuthorized','PmtrNot','ORIGINAL'),
       ('PROOF_PART','PtInvoicePayment','PROOF_SPLIT','01','PROOF_CUSTOMER','PROOF_A',10,'USD',0,10,'PmntPromised','PmtrNot',NULL);
