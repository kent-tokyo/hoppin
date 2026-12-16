-- Hoppin period replace: load (none), delete 202610
CREATE TABLE IF NOT EXISTS "SALES"."PUBLIC"."HOPPIN_LOAD_HISTORY" (
  load_id VARCHAR NOT NULL,
  target_table VARCHAR NOT NULL,
  periods VARCHAR NOT NULL,
  skipped_periods VARCHAR,
  cleared_periods VARCHAR,
  source_files VARCHAR,
  source_hashes VARCHAR,
  fingerprint VARCHAR,
  row_count NUMBER NOT NULL,
  status VARCHAR NOT NULL DEFAULT 'success',
  error VARCHAR,
  loaded_at TIMESTAMP_TZ NOT NULL DEFAULT CURRENT_TIMESTAMP()
);
ALTER TABLE "SALES"."PUBLIC"."HOPPIN_LOAD_HISTORY" ADD COLUMN IF NOT EXISTS fingerprint VARCHAR;
BEGIN TRANSACTION;
DELETE FROM "SALES"."PUBLIC"."SALES_LINES" WHERE "SALES_DATE" >= '2026-10-01' AND "SALES_DATE" < '2026-11-01';
INSERT INTO "SALES"."PUBLIC"."HOPPIN_LOAD_HISTORY" (load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, fingerprint, row_count)
  VALUES ('clear-202610', 'SALES.PUBLIC.SALES_LINES', '(none)', NULL, '202610', '', '', 'sha256:1f5feb740e9669652f014b616b06f8fe409264279fd3fb91b01338bfab989373', 0);
COMMIT;
