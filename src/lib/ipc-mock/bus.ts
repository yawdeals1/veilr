/** Mock event bus and handler types shared by the mock handler files. **Phase 0.** */
import type { ArgsOf, Command, EventName, Events, ResultOf, Unlisten } from "../ipc";

/** A mock implementation of one command. */
export type Handler<K extends Command> = (args: ArgsOf<K>) => ResultOf<K> | Promise<ResultOf<K>>;

/** A set of mock command implementations. */
export type Handlers = { [K in Command]?: Handler<K> };

type Listener = (payload: unknown) => void;
const listeners = new Map<EventName, Set<Listener>>();

/** Emit a mock event to every listener (handlers use this to push state). */
export function emit<K extends EventName>(name: K, payload: Events[K]): void {
  listeners.get(name)?.forEach((l) => l(payload));
}

/** Subscribe to a mock event. */
export function subscribe<K extends EventName>(name: K, handler: (payload: Events[K]) => void): Unlisten {
  let set = listeners.get(name);
  if (!set) {
    set = new Set();
    listeners.set(name, set);
  }
  const l = handler as Listener;
  set.add(l);
  return () => {
    set.delete(l);
  };
}
