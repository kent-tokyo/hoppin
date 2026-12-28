export interface InputSchema {
  version: number; source: string; format: string; sheet: string | null; sheets: string[];
  header_row: number | null; header_rows: number;
  columns: { name: string; data_type: string; max_chars: number; precision: number; scale: number }[];
}
export interface SavedContract { schema: InputSchema; optional: string[]; allow_extra: boolean; cast: boolean; max_length: Record<string, number> }
export interface ContractVersion { name: string; revision: number; created_at: number; created_by: string; contract: SavedContract }
export interface ContractHead {name:string;revision:number;source:string;created_at:number;created_by:string}
export interface DriftResult {
  name: string; revision: number; runtime: Record<string, unknown>;
  drift: { severity: string; changes: {code:string; severity:string; column:string|null; expected:string|null; actual:string|null; suggestions:string[]}[]; header_candidates:number[]; sheet_candidates:string[] };
}
// TOML inline values keep arbitrary Unicode column names quoted.
export function inlineToml(v: unknown): string {
  if (Array.isArray(v)) return `[${v.map(inlineToml).join(', ')}]`;
  if (v !== null && typeof v === 'object') return `{ ${Object.entries(v).map(([k,x])=>`${JSON.stringify(k)} = ${inlineToml(x)}`).join(', ')} }`;
  return JSON.stringify(v);
}
