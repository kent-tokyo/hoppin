// The engine's definition messages that people meet while building, said in
// the interface language. Anything else is shown as the engine wrote it.

export type ProblemText =
  | { kind: 'needs'; type: string; keys: string[]; either: boolean }
  | { kind: 'unknown'; type: string; key: string; suggestion: string | null };

export function readProblem(message: string): ProblemText | null {
  const needs = /\ban? ([\w-]+) step needs (.*)$/s.exec(message);
  if (needs && !needs[2].includes('not both')) {
    const clause = needs[2].replace(/\([^()]*(?:\([^()]*\)[^()]*)*\)/g, '').split(', for example')[0];
    const keys = [...clause.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
    if (keys.length) return { kind: 'needs', type: needs[1], keys, either: /^either |\bor\b/.test(clause) && !/and \/ or/.test(clause) };
  }
  const unknown = /unknown setting `([^`]+)` in an? ([\w-]+) step(?: \(did you mean `([^`]+)`)?/.exec(message);
  if (unknown) return { kind: 'unknown', key: unknown[1], type: unknown[2], suggestion: unknown[3] ?? null };
  return null;
}
