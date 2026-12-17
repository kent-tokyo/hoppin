-- Hoppin period replace: load 202612, delete 202612
CREATE TABLE IF NOT EXISTS "数据库"."销售"."HOPPIN_LOAD_HISTORY" (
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
ALTER TABLE "数据库"."销售"."HOPPIN_LOAD_HISTORY" ADD COLUMN IF NOT EXISTS fingerprint VARCHAR;
CREATE OR REPLACE TEMPORARY TABLE "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105" LIKE "数据库"."销售"."销售明细";
-- [load] source files are loaded into "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105" here (COPY INTO)
-- [check] must return 0, otherwise abort: stage has rows outside the months being loaded, or with an empty period column (total lines of reports often have one: --skip-total-rows or --skip-rows leaves them out)
SELECT COUNT(*) FROM "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105" WHERE "销售日期" IS NULL OR NOT ("销售日期" >= '2026-12-01' AND "销售日期" < '2027-01-01');
-- [check] must return 0, otherwise abort: a month being loaded has no rows in the source files
SELECT COUNT(*) FROM (VALUES ('202612')) AS m(ym)
  WHERE m.ym NOT IN (SELECT DISTINCT TO_CHAR("销售日期", 'YYYYMM') FROM "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105");
BEGIN TRANSACTION;
DELETE FROM "数据库"."销售"."销售明细" WHERE "销售日期" >= '2026-12-01' AND "销售日期" < '2027-01-01';
INSERT INTO "数据库"."销售"."销售明细" ("销售日期", "客户名称", "金额")
  SELECT "销售日期", "客户名称", "金额" FROM "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105";
-- [check] must return 0, otherwise abort: row count in the target does not match the source files
SELECT (SELECT COUNT(*) FROM "数据库"."销售"."销售明细" WHERE "销售日期" >= '2026-12-01' AND "销售日期" < '2027-01-01')
  - (SELECT COUNT(*) FROM "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105");
-- [record] file hashes and fingerprint are computed while loading
INSERT INTO "数据库"."销售"."HOPPIN_LOAD_HISTORY" (load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, fingerprint, row_count)
  SELECT 'daily-20270105', '数据库.销售.销售明细', '202612', '202701', NULL, '销售明细_202612.xlsx', NULL, NULL, COUNT(*) FROM "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105";
COMMIT;
DROP TABLE IF EXISTS "数据库"."销售"."HOPPIN_STAGE_销售明细_daily_20270105";
