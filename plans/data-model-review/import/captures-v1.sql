-- Append to orders-v1.sql (AssignmentRestart.py --orders). PROOF_CARD is the customer's payment of the whole PROOF_SPLIT
-- order through the seeded test gateway, which Java authorized, captured in two as each seller shipped (USD 54 and USD
-- 36, all of it) and declined once. java-payments copies the four responses and gives PROOF_B's book an incoming leg of
-- each capture, with its response and amount; the payment's own leg is excluded (moves_per_capture), and the
-- authorization and the declined capture are no movement (not_a_capture). The importer's own tests cover the captures
-- that fail.
INSERT INTO payment (payment_id, payment_type_enum_id, order_id, from_party_id, to_party_id, payment_gateway_config_id,
                     amount, amount_uom_id, applied_total, unapplied_total, status_id, reconcile_status_id)
VALUES ('PROOF_CARD','PtInvoicePayment','PROOF_SPLIT','PROOF_CUSTOMER','PROOF_B','TEST_APPROVE',90,'USD',0,90,'PmntDelivered','PmtrNot');
INSERT INTO payment_gateway_response (payment_gateway_response_id, payment_gateway_config_id, payment_operation_enum_id,
                                      payment_id, amount, amount_uom_id, reference_num, transaction_date, result_success,
                                      result_declined)
VALUES ('PROOF_AUTH','TEST_APPROVE','PgoAuthorize','PROOF_CARD',90,'USD','AUTH-1','2024-01-10 10:00:00','Y','N'),
       ('PROOF_CAPTURE_A','TEST_APPROVE','PgoCapture','PROOF_CARD',54,'USD','CAP-A','2024-01-12 10:00:00','Y','N'),
       ('PROOF_CAPTURE_B','TEST_APPROVE','PgoCapture','PROOF_CARD',36,'USD','CAP-B','2024-01-14 10:00:00','Y','N'),
       ('PROOF_DECLINED','TEST_APPROVE','PgoCapture','PROOF_CARD',36,'USD','CAP-X','2024-01-13 10:00:00','N','Y');
