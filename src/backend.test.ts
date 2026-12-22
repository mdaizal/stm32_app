import { expect, test, vi } from "vitest";

import { followSnapshots, type Snapshot } from "./backend";
import { deferred, fakeBackend, settle, snapshot } from "./testing";

function start() {
  const reply = deferred<Snapshot>();
  let emit!: (s: Snapshot) => void;
  const seen: Snapshot[] = [];
  const getSnapshot = vi.fn(() => reply.promise);
  const backend = fakeBackend({
    getSnapshot,
    onSnapshot: async (handler) => void (emit = handler),
  });
  const done = followSnapshots(backend, (s) => seen.push(s));
  return { reply, seen, done, getSnapshot, emit: (s: Snapshot) => emit(s) };
}

test("listens_before_asking", async () => {
  const listening = deferred<void>();
  const backend = fakeBackend({ onSnapshot: () => listening.promise });
  const done = followSnapshots(backend, () => {});
  await settle();
  expect(backend.getSnapshot).not.toHaveBeenCalled();
  listening.resolve();
  await done;
  expect(backend.getSnapshot).toHaveBeenCalledOnce();
});

test("reply_is_taken_when_no_event_came_first", async () => {
  const { reply, seen, done } = start();
  const first = snapshot({ presses: 1, pressTimes: ["a"] });
  reply.resolve(first);
  await done;
  expect(seen).toEqual([first]);
});

test("event_before_the_reply_wins_and_only_press_times_are_added", async () => {
  const { reply, seen, done, emit } = start();
  await settle();
  emit(snapshot({ received: 20, pressTimes: null }));
  reply.resolve(snapshot({ received: 10, connected: false, pressTimes: ["a"] }));
  await done;
  expect(seen.at(-1)).toEqual(snapshot({ received: 20, pressTimes: ["a"] }));
});

test("press_times_of_an_event_are_not_replaced_by_the_reply", async () => {
  const { reply, seen, done, emit } = start();
  await settle();
  emit(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  emit(snapshot({ presses: 2, received: 30, pressTimes: null }));
  reply.resolve(snapshot({ presses: 1, pressTimes: ["a"] }));
  await done;
  expect(seen).toHaveLength(2);
  expect(seen[1].received).toBe(30);
});
