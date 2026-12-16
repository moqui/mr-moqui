INSERT INTO product_store_setting (product_store_id, setting_type_enum_id, from_date, thru_date, setting_value)
VALUES ('PROOF_STORE', 'PsstContentLocation', '2024-01-01', '2024-02-01', 'first'),
       ('PROOF_STORE', 'PsstContentLocation', '2024-03-01', NULL, 'second');
INSERT INTO product_store_email (product_store_id, email_type_enum_id, from_date, thru_date, email_template_id, header_image_path)
VALUES ('PROOF_STORE', 'PsetOrderPlaced', '2024-01-01', '2024-02-01', 'PROOF_TEMPLATE', 'header1'),
       ('PROOF_STORE', 'PsetOrderPlaced', '2024-02-01', NULL, 'PROOF_TEMPLATE', 'header2');
