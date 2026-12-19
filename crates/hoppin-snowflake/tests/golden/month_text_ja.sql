-- Hoppin period replace: load 202611, delete 202611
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
CREATE OR REPLACE TEMPORARY TABLE "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611" LIKE "SALES"."PUBLIC"."売上明細";
-- [load] source files are loaded into "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611" here (COPY INTO)
-- [check] must return 0, otherwise abort: stage has rows outside the months being loaded, or with an empty period column (total lines of reports often have one: --skip-total-rows or --skip-rows leaves them out)
SELECT COUNT(*) FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611" WHERE "対象月" IS NULL OR NOT ("対象月" = '202611');
-- [check] must return 0, otherwise abort: a month being loaded has no rows in the source files
SELECT COUNT(*) FROM (VALUES ('202611')) AS m(ym)
  WHERE m.ym NOT IN (SELECT DISTINCT "対象月" FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611");
-- [check] must equal the total of 金額 computed from the source files, otherwise abort: total of 金額 in the stage does not match the source files
SELECT SUM("金額") FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611";
BEGIN TRANSACTION;
DELETE FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" = '202611';
INSERT INTO "SALES"."PUBLIC"."売上明細" ("対象月", "売上日", "得意先名", "金額")
  SELECT "対象月", "売上日", "得意先名", "金額" FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611";
-- [check] must return 0, otherwise abort: row count in the target does not match the source files
SELECT (SELECT COUNT(*) FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" = '202611')
  - (SELECT COUNT(*) FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611");
-- [check] must return 0, otherwise abort: total of 金額 in the target does not match the source files
SELECT IFF(EQUAL_NULL((SELECT SUM("金額") FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" = '202611'),
  (SELECT SUM("金額") FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611")), 0, 1);
INSERT INTO "SALES"."PUBLIC"."HOPPIN_LOAD_HISTORY" (load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, fingerprint, row_count)
  SELECT 'hoppin-202611', 'SALES.PUBLIC.売上明細', '202611', NULL, NULL, '売上明細表_202611.xlsx', 'sha256:0f1e2d3c', 'sha256:228b7fcd52a092dd717cf54f8cc9bf076a089a16e48c808367f8ab83ba6ca7dc', COUNT(*) FROM "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611";
COMMIT;
DROP TABLE IF EXISTS "SALES"."PUBLIC"."HOPPIN_STAGE_売上明細_hoppin_202611";
