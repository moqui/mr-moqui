-- Rows of the full rehearsal's evidence test (import_evidence::step9_full_rehearsal_on_the_java_schema), loaded into the
-- empty Java schema's copy: three sets with rows that need nothing but the target's seed, so each is interrupted after
-- its first page (--page-size 1), resumed and compared, and every set completes.
INSERT INTO sequence_value_item (seq_name, seq_num, last_updated_stamp) VALUES
    ('RehearsalSequenceA', 100100, '2024-01-02 03:04:05'),
    ('RehearsalSequenceB', 100200, '2024-01-02 03:04:06'),
    ('RehearsalSequenceC', 100300, NULL);
INSERT INTO screen_path_alias (alias_path, from_date, thru_date, screen_path, last_updated_stamp) VALUES
    ('rehearsal/one', '2024-01-01 00:00:00', NULL, 'apps/tools', '2024-01-01 00:00:00'),
    ('rehearsal/two', '2024-01-01 00:00:00', '2025-01-01 00:00:00', 'apps/system', '2024-01-01 00:00:00'),
    ('rehearsal/two', '2025-01-01 00:00:00', NULL, 'apps/tools', '2025-01-01 00:00:00');
INSERT INTO uom_conversion (uom_conversion_id, uom_id, to_uom_id, conversion_factor, last_updated_stamp) VALUES
    ('RehearsalTbMb', 'DATA_Tb', 'DATA_Mb', 1000000, '2024-01-02 00:00:00'),
    ('RehearsalGbKb', 'DATA_Gb', 'DATA_Kb', 1000000, '2024-01-02 00:00:00'),
    ('RehearsalMbB', 'DATA_Mb', 'DATA_b', 1000000, '2024-01-02 00:00:00');
