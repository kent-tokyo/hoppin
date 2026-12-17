-- Hoppin period replace: load 202601-202610, delete 202601-202612
CREATE TABLE IF NOT EXISTS "資料庫"."銷售"."HOPPIN_LOAD_HISTORY" (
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
ALTER TABLE "資料庫"."銷售"."HOPPIN_LOAD_HISTORY" ADD COLUMN IF NOT EXISTS fingerprint VARCHAR;
CREATE OR REPLACE TEMPORARY TABLE "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026" LIKE "資料庫"."銷售"."銷售明細";
-- [load] source files are loaded into "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026" here (COPY INTO)
-- [check] must return 0, otherwise abort: stage has rows outside the months being loaded, or with an empty period column (total lines of reports often have one: --skip-total-rows or --skip-rows leaves them out)
SELECT COUNT(*) FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026" WHERE "年月" IS NULL OR NOT ("年月" IN ('202601', '202602', '202603', '202604', '202605', '202606', '202607', '202608', '202609', '202610'));
-- [check] must return 0, otherwise abort: a month being loaded has no rows in the source files
SELECT COUNT(*) FROM (VALUES ('202601'), ('202602'), ('202603'), ('202604'), ('202605'), ('202606'), ('202607'), ('202608'), ('202609'), ('202610')) AS m(ym)
  WHERE m.ym NOT IN (SELECT DISTINCT "年月" FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026");
-- [check] must equal the total of 金額 computed from the source files, otherwise abort: total of 金額 in the stage does not match the source files
SELECT SUM("金額") FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026";
BEGIN TRANSACTION;
DELETE FROM "資料庫"."銷售"."銷售明細" WHERE "年月" IN ('202601', '202602', '202603', '202604', '202605', '202606', '202607', '202608', '202609', '202610', '202611', '202612');
INSERT INTO "資料庫"."銷售"."銷售明細" ("年月", "客戶名稱", "金額")
  SELECT "年月", "客戶名稱", "金額" FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026";
-- [check] must return 0, otherwise abort: row count in the target does not match the source files
SELECT (SELECT COUNT(*) FROM "資料庫"."銷售"."銷售明細" WHERE "年月" IN ('202601', '202602', '202603', '202604', '202605', '202606', '202607', '202608', '202609', '202610'))
  - (SELECT COUNT(*) FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026");
-- [check] must return 0, otherwise abort: total of 金額 in the target does not match the source files
SELECT IFF(EQUAL_NULL((SELECT SUM("金額") FROM "資料庫"."銷售"."銷售明細" WHERE "年月" IN ('202601', '202602', '202603', '202604', '202605', '202606', '202607', '202608', '202609', '202610')),
  (SELECT SUM("金額") FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026")), 0, 1);
-- [record] file hashes and fingerprint are computed while loading
INSERT INTO "資料庫"."銷售"."HOPPIN_LOAD_HISTORY" (load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, fingerprint, row_count)
  SELECT 'year-2026', '資料庫.銷售.銷售明細', '202601-202610', NULL, '202611-202612', '銷售明細_202601.xlsx
銷售明細_202602.xlsx
銷售明細_202603.xlsx
銷售明細_202604.xlsx
銷售明細_202605.xlsx
銷售明細_202606.xlsx
銷售明細_202607.xlsx
銷售明細_202608.xlsx
銷售明細_202609.xlsx
銷售明細_202610.xlsx', NULL, NULL, COUNT(*) FROM "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026";
COMMIT;
DROP TABLE IF EXISTS "資料庫"."銷售"."HOPPIN_STAGE_銷售明細_year_2026";
