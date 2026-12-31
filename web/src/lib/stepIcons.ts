/**
 * The picture of each step and action type. Types share one picture per
 * family, so that a flow can be read at a glance and a new type only has to
 * name its family. Drawn for Hoppin on a 24 x 24 grid (see DESIGN.md).
 */

/** `body` is outlined and tinted, `line` only outlined, `mark` is what the family does. */
export type Glyph = { body?: string; line?: string; mark?: string };

const SHEET = 'M6 3.5h8l4 4v13H6z';
const CIRCLE = 'M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 1 0 0-17z';

export const GLYPHS = {
  text: { body: SHEET, line: 'M14 3.5v4h4', mark: 'M9 11.5h6M9 14.5h6M9 17.5h3.5' },
  table: { body: 'M3.5 5h17v14h-17z', line: 'M3.5 9.5h17M9.5 9.5V19', mark: 'M12.5 12.75h5M12.5 16h5' },
  data: {
    body: SHEET,
    line: 'M14 3.5v4h4',
    mark: 'M10.6 11c-1.1 0-1.1.8-1.1 1.6S9.3 14 8.5 14c.8 0 1 .6 1 1.4s0 1.6 1.1 1.6M13.4 11c1.1 0 1.1.8 1.1 1.6s.2 1.4 1 1.4c-.8 0-1 .6-1 1.4s0 1.6-1.1 1.6',
  },
  database: {
    body: 'M4.5 6v12c0 1.66 3.36 3 7.5 3s7.5-1.34 7.5-3V6c0-1.66-3.36-3-7.5-3S4.5 4.34 4.5 6z',
    line: 'M4.5 6c0 1.66 3.36 3 7.5 3s7.5-1.34 7.5-3',
    mark: 'M4.5 12c0 1.66 3.36 3 7.5 3s7.5-1.34 7.5-3',
  },
  web: { body: CIRCLE, line: 'M3.5 12h17', mark: 'M12 3.5c-5 4.8-5 12.2 0 17c5-4.8 5-12.2 0-17z' },
  columns: { body: 'M3.5 4.5h17v15h-17z', line: 'M9 4.5v15M15 4.5v15', mark: 'M11 8.5h2M11 12h2M11 15.5h2' },
  calc: { body: 'M5.5 3.5h13v17h-13z', line: 'M8.5 6.5h7v3h-7z', mark: 'M9 13h.01M12 13h.01M15 13h.01M9 16.75h.01M12 16.75h.01M15 16.75h.01' },
  filter: { body: 'M3.5 4.5h17L14 12.5v7L10 17v-4.5z', mark: 'M8 7.75h8' },
  merge: { body: 'M3 4h5v5H3zM3 15h5v5H3zM15.5 9.25H21v5.5h-5.5z', mark: 'M8 6.5h1.5c3 0 2.5 5.5 6 5.5M8 17.5h1.5c3 0 2.5-5.5 6-5.5' },
  branch: { body: 'M3 9.25h5.5v5.5H3zM16 4h5v5h-5zM16 15h5v5h-5z', mark: 'M8.5 12c3.5 0 3-5.5 6-5.5H16M8.5 12c3.5 0 3 5.5 6 5.5H16' },
  aggregate: { body: 'M4 4h16v16H4z', mark: 'M15.5 8h-7l4 4l-4 4h7' },
  sort: { line: 'M12 6h8.5M12 11.5h6M12 17h3.5', mark: 'M6.5 4.5v15M3.5 16.5l3 3l3-3' },
  reshape: {
    body: 'M3.5 3.5H9v12H3.5zM11.5 15h9v5.5h-9z',
    line: 'M3.5 7.5H9M3.5 11.5H9M14.5 15v5.5M17.5 15v5.5',
    mark: 'M12 6h3c1.7 0 2.5.8 2.5 2.5V12M15.2 9.8l2.3 2.3l2.3-2.3',
  },
  check: { body: 'M12 3l7.5 2.8v5.7c0 4.6-3.1 7.9-7.5 9.5c-4.4-1.6-7.5-4.9-7.5-9.5V5.8z', mark: 'M8.5 12l2.5 2.5l4.5-5' },
  wait: { body: CIRCLE, mark: 'M12 7.5V12l3 2' },
  command: { body: 'M3 4.5h18v15H3z', line: 'M12.5 15H17', mark: 'M6.5 9l3 3l-3 3' },
  run: { body: 'M4 4h16v16H4z', mark: 'M10 8.5v7l5.5-3.5z' },
  folder: { body: 'M3 5.5h7L12 8h9v11H3z', mark: 'M9 13.5h6M12.8 11l2.5 2.5l-2.5 2.5' },
  flag: { body: 'M6 4.5c3-1.5 5.5 1.5 8.5.5c1.5-.5 2.5-.7 4-.5v9c-1.5-.2-2.5 0-4 .5c-3 1-5.5-2-8.5-.5z', line: 'M6 3v18' },
  message: { body: 'M3.5 4.5h17v12H12l-4.5 4v-4h-4z', mark: 'M7.5 9h9M7.5 12.5H13' },
} satisfies Record<string, Glyph>;

export type Family = keyof typeof GLYPHS;

/** Formats and services, which have the same picture for reading and writing. */
const SOURCES: Partial<Record<Family, string>> = {
  text: 'csv ltsv fixed-width regex properties',
  table: 'excel ods reference parquet arrow dbf sas spss stata shapefile',
  data: 'json json-group xml avro geojson',
  database: 'db access geopackage mongodb clickhouse firebird cassandra dynamodb elasticsearch trino',
  web: 'rest kafka ldap',
};

const STEPS: Partial<Record<Family, string>> = {
  table: 'data-grid from-result to-result',
  data: 'json-explode xml-explode yaml-fields json-block json-block-output',
  database: 'db-sync db-lookup db-query dimension neo4j-cypher neo4j-csv mongodb-delete',
  web: 'http sftp-upload',
  columns: 'select remove copy-field set-constant rename constant cast map if-null if-null-type split csv-fields hop-field-split set-variables pass',
  calc: 'calc sql sequence unit-convert window repeat javascript',
  filter: 'filter unique unique-consecutive',
  merge: 'join lookup append fuzzy-cluster fuzzy-lookup',
  branch: 'switch hierarchy',
  aggregate: 'group-by group-by-all json-group profile',
  sort: 'sort',
  reshape: 'pivot hop-pivot unpivot flatten split-rows clone-rows text-chunk',
  check: 'quality-gate schema-contract reconcile validate mask diff file-exists detect-last-row detect-empty',
  wait: 'delay delay-fields',
  command: 'external-udf',
  run: 'run-each',
  folder: 'file-list',
  flag: 'abort',
  message: 'log',
};

const ACTIONS: Partial<Record<Family, string>> = {
  text: 'create-file write-file',
  database: 'sql snowflake-warehouse snowflake-replace-staged',
  web: 'publish-s3 sftp-get sftp-put download',
  columns: 'set-variables',
  merge: 'join',
  check: 'file-exists file-fresh folder-empty file-metrics compare-files check row-count check-db check-system check-table check-site run-tests',
  wait: 'wait',
  command: 'shell',
  run: 'pipeline pipeline-each-row workflow repeat end-repeat',
  folder: 'copy-files move-files delete-files create-folder delete-folder',
  flag: 'success fail',
  message: 'log notify mail',
};

const byType = (families: Partial<Record<Family, string>>) =>
  new Map(Object.entries(families).flatMap(([family, types]) => types.split(' ').map((ty) => [ty, family as Family] as const)));

const sources = byType(SOURCES);
const steps = byType(STEPS);
const actions = byType(ACTIONS);

/** The family of a type; undefined when it has not been given one. */
export function familyOf(type: string, kind = 'pipeline'): Family | undefined {
  if (kind === 'workflow') return actions.get(type);
  return steps.get(type) ?? sources.get(type.replace(/-(input|output)$/, ''));
}
