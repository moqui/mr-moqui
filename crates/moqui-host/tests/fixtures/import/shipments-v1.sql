-- Append to orders-v1.sql, whose PROOF_SHIP carries both sellers' lines: java-shipments runs before java-orders.
-- PROOF_SHIP's package has an outgoing label Java bought and refunded and a return tracking code typed by hand (no
-- issuance, tracking_by_hand). PROOF_MOVE moves stock between two of PROOF_B's facilities with a return label. The two
-- sellers' lines leave PROOF_SHIP's segment and label with no organization; the transfer's are PROOF_B's.
INSERT INTO facility (facility_id, owner_party_id) VALUES ('PROOF_WH1','PROOF_B'), ('PROOF_WH2','PROOF_B');
INSERT INTO shipment_item (shipment_id, product_id, quantity) VALUES ('PROOF_SHIP','PROOF_STOCK',2);
INSERT INTO shipment (shipment_id, from_party_id, to_party_id, cost_uom_id)
VALUES ('PROOF_MOVE','PROOF_B','PROOF_B','USD');
UPDATE shipment SET cost_uom_id='USD', status_id='ShipShipped' WHERE shipment_id='PROOF_SHIP';
INSERT INTO shipment_route_segment (shipment_id, shipment_route_segment_seq_id, origin_facility_id, destination_facility_id,
                                    carrier_party_id, shipment_method_enum_id, cost_uom_id)
VALUES ('PROOF_SHIP','01',NULL,NULL,'_NA_','ShMthGround','USD'),
       ('PROOF_MOVE','01','PROOF_WH1','PROOF_WH2','_NA_','ShMthGround',NULL);
INSERT INTO shipment_package (shipment_id, shipment_package_seq_id, weight, weight_uom_id)
VALUES ('PROOF_SHIP','01',2.5,'WT_lb'), ('PROOF_MOVE','01',1,'WT_lb');
INSERT INTO shipment_package_content (shipment_id, shipment_package_seq_id, product_id, quantity)
VALUES ('PROOF_SHIP','01','PROOF_STOCK',2);
INSERT INTO shipment_package_route_seg (shipment_id, shipment_package_seq_id, shipment_route_segment_seq_id,
    tracking_code, label_date, label_url, gateway_label_id, gateway_refund_id, gateway_refund_status, base_amount,
    return_tracking_code, return_label_date, return_gateway_label_id, return_actual_amount)
VALUES ('PROOF_SHIP','01','01','1Z001','2024-01-15 09:00:00','https://labels.invalid/1Z001','LBL-1','RF-1','SUCCESS',7.50,
        'RT-TYPED',NULL,NULL,NULL),
       ('PROOF_MOVE','01','01',NULL,NULL,NULL,NULL,NULL,NULL,NULL,'1Z002','2024-01-16 09:00:00','LBL-2',4.25);
