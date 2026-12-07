// Stand-in for @tauri-apps/api/event in the capture harness: listeners go
// into a local bus that main.ts drives with `emit`.
type Handler<T> = (event: { event: string; payload: T }) => void;
const handlers = new Map<string, Set<Handler<any>>>();

export async function listen<T>(event: string, handler: Handler<T>): Promise<() => void> {
  if (!handlers.has(event)) handlers.set(event, new Set());
  handlers.get(event)!.add(handler);
  return () => handlers.get(event)?.delete(handler);
}

export async function emit(event: string, payload?: unknown): Promise<void> {
  handlers.get(event)?.forEach((h) => h({ event, payload }));
}
