/**
 * Makes the whole window a drop target for files.
 * Returns a function that removes the listeners.
 */
export function listenForDrops(onfile: (f: File) => void, onover: (over: boolean) => void): () => void {
  // dragenter / dragleave fire for every child element; count them.
  let depth = 0;
  const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files') ?? false;
  const enter = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth++;
    onover(true);
  };
  const leave = () => {
    depth = Math.max(0, depth - 1);
    if (depth === 0) onover(false);
  };
  const over = (e: DragEvent) => e.preventDefault();
  const drop = (e: DragEvent) => {
    e.preventDefault();
    depth = 0;
    onover(false);
    const f = e.dataTransfer?.files?.[0];
    if (f) onfile(f);
  };
  window.addEventListener('dragenter', enter);
  window.addEventListener('dragleave', leave);
  window.addEventListener('dragover', over);
  window.addEventListener('drop', drop);
  return () => {
    window.removeEventListener('dragenter', enter);
    window.removeEventListener('dragleave', leave);
    window.removeEventListener('dragover', over);
    window.removeEventListener('drop', drop);
  };
}
