INSERT INTO uom_conversion (uom_conversion_id, uom_id, to_uom_id, from_date, thru_date, conversion_factor, conversion_offset)
VALUES ('LEN_ft_in', 'LEN_ft', 'LEN_in', NULL, NULL, 12, 0),
       ('PROOF_FX_CHF_USD', 'CHF', 'USD', '2024-01-01', NULL, 1.1234567890125, 0),
       ('PROOF_FX_JPY_USD', 'JPY', 'USD', '2024-01-01', NULL, 0.0066666666666666671, 0),
       ('PROOF_FX_TINY', 'KRW', 'USD', '2024-01-01', NULL, 0.0000000000004, 0);
