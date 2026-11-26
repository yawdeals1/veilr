/**
 * Browser mock of the Rust core, used when `src/lib/ipc.ts` runs outside Tauri.
 * **Phase 0.** Handlers live in two files so each track extends only its own:
 * `overlay.ts` (Track A) and `data.ts` (Track B).
 */
import type { ArgsOf, Command, EventName, Events, ResultOf, Unlisten } from "../ipc";
import { emit, subscribe, type Handler, type Handlers } from "./bus";
import { dataHandlers } from "./data";
import { overlayHandlers } from "./overlay";

export { emit };
export type { Handler, Handlers };

const handlers: Handlers = { ...overlayHandlers, ...dataHandlers };

/** The mock backend `ipc.ts` falls back to. */
export const mockBackend = {
  async invoke<K extends Command>(cmd: K, args: ArgsOf<K>): Promise<ResultOf<K>> {
    const h = handlers[cmd] as Handler<K> | undefined;
    if (!h) {
      throw { code: "internal", message: `Mock backend has no handler for ${cmd}.`, action: null };
    }
    // Simulate the async IPC hop.
    await Promise.resolve();
    return h(args);
  },

  listen<K extends EventName>(name: K, handler: (payload: Events[K]) => void): Unlisten {
    return subscribe(name, handler);
  },
};
