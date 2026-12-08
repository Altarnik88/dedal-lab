export interface KeyStore {
  keyFor(fingerprint: string): string;
  settle(fingerprint: string, status: number | null): void;
}

export function fingerprint(method: string, path: string, body: unknown): string {
  return `${method}\n${path}\n${JSON.stringify(body)}`;
}

export function createKeyStore(random: () => string = () => crypto.randomUUID()): KeyStore {
  const held = new Map<string, string>();
  return {
    keyFor(value) {
      const existing = held.get(value);
      if (existing) return existing;
      const key = random();
      held.set(value, key);
      return key;
    },
    settle(value, status) {
      if (status === null || status >= 500) return;
      held.delete(value);
    },
  };
}

export async function commitMutation<T>(
  store: KeyStore,
  value: string,
  send: (key: string) => Promise<T>,
): Promise<T> {
  const key = store.keyFor(value);
  try {
    const result = await send(key);
    store.settle(value, 200);
    return result;
  } catch (error) {
    const status = typeof error === "object" && error !== null && "status" in error && typeof error.status === "number"
      ? error.status
      : null;
    store.settle(value, status);
    throw error;
  }
}
