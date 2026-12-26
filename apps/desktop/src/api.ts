import { invoke } from "@tauri-apps/api/core";

export type InvokeResult<T> = { ok: true; data: T } | { ok: false; error: string };

let errorReporter: ((msg: string) => void) | null = null;

export function setApiErrorReporter(fn: (msg: string) => void): void {
  errorReporter = fn;
}

/**
 * Guarded wrapper around Tauri `invoke` so unhandled promise rejections never leak
 * and failures surface cleanly in the UI status bar unless `silent` is true.
 */
export async function safeInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
  options?: { silent?: boolean }
): Promise<InvokeResult<T>> {
  try {
    const data = await invoke<T>(cmd, args);
    return { ok: true, data };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    if (!options?.silent && errorReporter) {
      errorReporter(message);
    }
    return { ok: false, error: message };
  }
}
