/** The files a run wrote that can be looked at or downloaded here. */
export interface OutputFile {
  index: number;
  step: string;
  name: string;
  bytes: number;
}

export async function outputFiles(id: number): Promise<OutputFile[]> {
  const res = await fetch(`/api/pipeline/run/${id}/outputs`);
  return res.ok ? res.json() : [];
}

export const outputUrl = (id: number, index: number) => `/api/pipeline/run/${id}/outputs/${index}`;
