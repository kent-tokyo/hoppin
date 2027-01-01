// Which settings of a step are shown first, and which take one of a few values.

/** Shown first; the others wait under "More settings" until they hold a value. */
const MAIN: Record<string, string[]> = {
  'csv-input': ['file', 'encoding', 'delimiter', 'header'],
  'excel-input': ['file', 'sheet', 'header-row', 'range'],
  'csv-output': ['file', 'encoding', 'delimiter'],
  'json-input': ['file', 'format', 'path'],
  'json-group-output': ['file', 'config'],
  'json-block-output': ['file', 'fields'],
  'neo4j-csv': ['folder', 'source'],
  'xml-output': ['file', 'template'],
  'xml-input': ['file', 'loop', 'fields'],
  'fixed-width-input': ['file', 'encoding', 'fields', 'copybook'],
  'fixed-width-output': ['file', 'encoding', 'fields'],
  'dbf-input': ['file', 'encoding'],
  'avro-input': ['file'],
  'avro-output': ['file'],
  'access-input': ['file', 'table', 'password'],
  'arrow-input': ['file'],
  'arrow-output': ['file'],
  'regex-input': ['file', 'encoding', 'pattern'],
  'sas-input': ['file'],
  'spss-input': ['file'],
  'stata-input': ['file'],
  'shapefile-input': ['file'],
  'geojson-input': ['file'],
  'geopackage-input': ['file', 'table'],
  'ltsv-input': ['file', 'encoding'],
  'ltsv-output': ['file', 'encoding'],
  'dbf-output': ['file', 'encoding'],
  'ods-output': ['file', 'sheet'],
  'elasticsearch-input': ['url', 'index', 'query'],
  'elasticsearch-output': ['url', 'index', 'id-column'],
  'trino-input': ['url', 'query', 'table'],
  'clickhouse-input': ['url', 'query', 'table'],
  'clickhouse-output': ['url', 'table'],
  'firebird-input': ['url', 'query', 'table'],
  'firebird-output': ['url', 'table'],
  'cassandra-input': ['url', 'query', 'table'],
  'cassandra-output': ['url', 'table'],
  'dynamodb-input': ['url', 'table'],
  'dynamodb-output': ['url', 'table'],
  'rest-input': ['url', 'method', 'headers', 'path'],
  'db-input': ['url', 'query', 'table'],
  'db-output': ['url', 'table', 'mode', 'keys', 'sum-columns'],
  'db-sync': ['url', 'table', 'keys'],
  join: ['left', 'right', 'keys', 'right-keys', 'how'],
  lookup: ['from', 'keys', 'values', 'mode', 'unmatched', 'match-count', 'match-status'],
  profile: ['sample-size','sampling','seed', 'dataset'],
  'external-udf': ['transport', 'url', 'program', 'arguments', 'module', 'module-sha256', 'plugin-id', 'plugin-version', 'columns', 'outputs', 'batch-size', 'fuel', 'memory'],
  'fuzzy-cluster': ['columns','block-by','threshold','normalize'],
  'quality-gate': ['rules', 'rules-file', 'rules-version', 'rules-sha256', 'report-column'],
  'schema-contract': ['columns', 'optional', 'allow-extra', 'cast'],
  reconcile: ['from', 'metrics', 'tolerance', 'excluded', 'exclusion-reason', 'action'],
  'unit-convert': ['column', 'into', 'from', 'to', 'scale', 'rounding'],
  hierarchy: ['id', 'parent', 'mode', 'include-self', 'max-depth', 'max-rows'],
  'db-lookup': ['url', 'table', 'query', 'keys', 'values'],
  'group-by': ['group', 'aggregates'],
  'group-by-all': ['group', 'aggregates'],
  sql: ['sql', 'with'],
  sequence: ['column', 'start', 'increment'],
  split: ['column', 'separator', 'into'],
  'split-rows': ['column', 'separator', 'to'],
  'clone-rows': ['count', 'count-column'],
  'json-explode': ['column', 'path', 'fields'],
  'xml-explode': ['column', 'loop', 'fields'],
  pivot: ['key', 'value', 'columns', 'group'],
  'hop-pivot': ['key', 'value', 'columns', 'group'],
  'db-query': ['url', 'query', 'params'],
  diff: ['reference', 'compare', 'keys', 'values'],
  dimension: ['url', 'table', 'keys', 'fields', 'update', 'key'],
  'file-list': ['folder', 'pattern', 'subfolders'],
  http: ['url', 'url-column', 'method', 'result'],
  'run-each': ['file', 'params'],
  'parquet-read': ['file-column', 'columns'],
  'sftp-upload': ['host', 'port', 'user', 'password', 'source', 'folder'],
  'kafka-input': ['servers', 'topic', 'from'],
  pipeline: ['file', 'params'],
  'sftp-get': ['host', 'port', 'user', 'password', 'remote', 'local'],
  'sftp-put': ['host', 'port', 'user', 'password', 'remote', 'local'],
  'file-metrics': ['source', 'metric', 'is', 'value'],
  download: ['url', 'file'],
  'check-site': ['url', 'urls'],
  'check-table': ['url', 'table', 'query', 'where', 'min-rows', 'max-decrease', 'column', 'max-age'],
  repeat: ['file', 'params', 'until'],
  shell: ['command', 'program', 'arguments'],
};

/** Run behavior every step takes: never shown first. */
const COMMON = new Set(['send', 'retries', 'retry-wait', 'parallel']);

export function isMain(type: string, key: string): boolean {
  if (key === 'note') return true;
  if (COMMON.has(key)) return false;
  return MAIN[type]?.includes(key) ?? true;
}

/** Settings with a closed set of values (written as TOML strings). */
const CHOICES: Record<string, string[]> = {
  send: ['copy', 'distribute'],
  'db-output.mode': ['insert', 'insert-new', 'upsert', 'update', 'delete'],
  'join.how': ['inner', 'left', 'right', 'full', 'cross'],
  'csv-output.line-ending': ['lf', 'crlf', 'cr', 'none', 'native'],
  'parquet-output.compression': ['snappy', 'zstd', 'none'],
  'avro-output.compression': ['null', 'deflate', 'snappy', 'zstd'],
  'arrow-output.compression': ['none', 'lz4', 'zstd'],
  'regex-input.unmatched': ['error', 'reject', 'skip'],
  'fixed-width-input.records': ['lines', 'fixed'],
  'fixed-width-output.line-ending': ['crlf', 'lf', 'none'],
  'json-input.format': ['lines', 'array', 'yaml'],
  'json-output.format': ['lines', 'array'],
  'hierarchy.mode': ['paths','ancestors'],
  'unit-convert.rounding': ['half-even','error'],
  'lookup.keep': ['first', 'last'],
  'lookup.mode': ['first', 'last', 'all', 'error', 'count', 'collect', 'priority', 'unique-only'],
  'lookup.unmatched': ['default', 'skip', 'error'],
  'reconcile.action': ['error', 'warn', 'hold'],
  'external-udf.transport': ['rest', 'process', 'wasm', 'native'],
  'db-lookup.keep': ['first', 'last'],
  'file-metrics.metric': ['count', 'size'],
  'file-metrics.scale': ['bytes', 'kbytes', 'mbytes', 'gbytes'],
  'kafka-input.from': ['earliest', 'latest'],
};

export function choices(type: string, key: string): string[] | null {
  return CHOICES[`${type}.${key}`] ?? (key === 'send' ? CHOICES.send : null);
}

/** Usual values offered while typing; anything else can be typed too. */
export const SUGGESTIONS: Record<string, string[]> = {
  encoding: ['utf-8', 'shift_jis', 'euc-jp', 'gbk', 'gb18030', 'big5', 'euc-kr', 'utf-16le', 'windows-1252'],
  delimiter: [',', '\\t', ';', '|'],
};
