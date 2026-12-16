-- Java's order decisions and budget reviews (M5), which no Java service wrote. Load with the orders and owners fixtures:
-- PROOF_SINGLE is sold by PROOF_A, PROOF_SPLIT by PROOF_A and PROOF_B, and PROOF_PLAN is in PROOF_ORG's period.
-- PROOF_SINGLE is refused for two reasons and then approved, and that approval invalidated: one approval of the order,
-- voided, with both decisions. PROOF_SPLIT's decision has two sellers and is held (owner_conflict). PROOF_PLAN's review is
-- an approved approval of the budget. A decision meant for another status and a review with another result are held for
-- review, which the importer's own tests cover.
INSERT INTO order_decision (order_id, decision_date, decision_by_party_id, status_id, invalidated_date, approved_amount,
    last_updated_stamp)
VALUES ('PROOF_SINGLE','2024-01-02 09:00:00','PROOF_MANAGER','OrderRejected',NULL,NULL,'2024-01-02'),
       ('PROOF_SINGLE','2024-01-03 09:00:00','PROOF_MANAGER','OrderApproved','2024-01-04 09:00:00',NULL,'2024-01-04'),
       ('PROOF_SPLIT','2024-01-03 09:00:00','PROOF_MANAGER','OrderApproved',NULL,NULL,'2024-01-03');
INSERT INTO order_decision_reason (order_id, decision_date, decision_reason_enum_id, last_updated_stamp)
VALUES ('PROOF_SINGLE','2024-01-02 09:00:00','OdrFraud','2024-01-02'),
       ('PROOF_SINGLE','2024-01-02 09:00:00','OdrPayment','2024-01-02');
INSERT INTO budget_review (budget_review_id, budget_id, party_id, budget_review_result_enum_id, review_date,
    last_updated_stamp)
VALUES ('PROOF_PLAN_REVIEW','PROOF_PLAN','PROOF_MANAGER','BrrApproved','2024-01-05 09:00:00','2024-01-05');
