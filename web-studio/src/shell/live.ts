import type { Store } from "../core/store";

type Incoming =
  | { type: "html"; html: string; source?: string; title?: string }
  | { type: "log"; title?: string; detail?: string; message?: string };

const SEND_DELAY_MS = 300;
const MAX_BACKOFF_MS = 15_000;

/** The declared server, or null on static hosts. `?server=` may only name this origin or a loopback host. */
function serverUrl(store: Store): URL | null {
  const param = new URLSearchParams(location.search).get("server");
  const meta = document.querySelector<HTMLMetaElement>('meta[name="hyperframes-server"]');
  if (param === null && !meta) return null;
  const value = param ?? "";
  if (!/^(https?:)?\/\//.test(value)) return new URL(location.origin);
  try {
    const url = new URL(value, location.href);
    if (url.origin === location.origin || ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)) return url;
  } catch { /* reported below */ }
  store.set({ error: `Server ${value} is not this origin or a local address` });
  return null;
}

export async function connectLive(store: Store): Promise<void> {
  const base = serverUrl(store);
  if (!base) return;
  try {
    const res = await fetch(new URL("/api/health", base));
    if (!res.ok || !res.headers.get("content-type")?.includes("json")) return;
    await res.json();
  } catch {
    return;
  }

  const url = new URL("/api/ws", base);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  let socket: WebSocket | null = null;
  let backoff = 500;
  let timer = 0;
  /** Document text both sides hold. Comparing against it is what prevents echoes. */
  let synced = store.s.html;

  const push = () => {
    if (socket?.readyState !== WebSocket.OPEN || store.s.html === synced) return;
    synced = store.s.html;
    socket.send(JSON.stringify({ type: "html", html: synced }));
  };
  /** Sends a waiting local edit now; returns its text, or null when nothing was waiting. */
  const flush = async (): Promise<string | null> => {
    await store.idle();
    clearTimeout(timer);
    if (store.s.html === synced) return null;
    push();
    return store.s.html;
  };
  store.on(["html"], () => {
    clearTimeout(timer);
    timer = window.setTimeout(push, SEND_DELAY_MS);
  });

  const receive = async (data: unknown) => {
    let m: Incoming;
    try {
      m = JSON.parse(String(data)) as Incoming;
    } catch {
      return store.log("server", "Unreadable message", String(data).slice(0, 200));
    }
    if (m.type === "log") return store.log("agent", m.title ?? "Log", m.detail ?? m.message ?? "");
    if (m.type !== "html" || typeof m.html !== "string") return;
    const local = await flush();
    if (m.html === store.s.html) { synced = m.html; return; }
    const result = await store.setHtml(m.html);
    if (!result) return;
    // After a conflict the peer last received the local text, so `synced` stays there and the winning text is sent back.
    if (local === null) synced = result.html;
    else store.log("local", "Local edit replaced by server", "Undo restores it");
    store.log("agent", m.title ?? "Document updated", m.source ?? "");
  };

  let inbox: Promise<void> = Promise.resolve();
  const connect = () => {
    socket = new WebSocket(url);
    socket.onopen = () => { backoff = 500; store.set({ connected: true }); push(); };
    socket.onmessage = (e) => { inbox = inbox.then(() => receive(e.data)); };
    socket.onclose = () => {
      store.set({ connected: false });
      setTimeout(connect, backoff);
      backoff = Math.min(MAX_BACKOFF_MS, backoff * 2);
    };
  };
  connect();
}
