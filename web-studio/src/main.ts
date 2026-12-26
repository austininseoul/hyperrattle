import "./styles/tokens.css";
import { Store } from "./core/store";
import { demos } from "./demos/index";
import { createEngine } from "./engine/client";
import { FrameScheduler } from "./engine/frames";
import { mountShell } from "./shell/index";
import { installKeys } from "./shell/keys";
import { connectLive } from "./shell/live";

declare global {
  interface Window {
    studio: Store;
    /** True once the engine has loaded the first composition and its catalogues. */
    __HYPERRATTLE_READY__?: boolean;
  }
}

function engineStatus(status: "ready" | "error"): void {
  document.getElementById("app")!.dataset.engineStatus = status;
  window.__HYPERRATTLE_READY__ = status === "ready";
}

async function boot(): Promise<void> {
  const engine = createEngine((e) => {
    engineStatus("error");
    store.set({ status: "Engine stopped", error: e.message, playing: false });
  });
  const store = new Store(engine);
  window.studio = store;
  store.set({
    theme: document.documentElement.dataset.theme === "light" ? "light" : "dark",
    drawerOpen: localStorage.getItem("hr.drawer") === "open",
  });

  const open = async (title: string, html: string) => {
    await store.load(html);
    // A rejected document leaves the previous one open, so the title must not change either.
    if (store.s.error === null) current = title;
    shell.setTitle(current);
  };
  const wanted = new URLSearchParams(location.search).get("demo");
  const first = demos.find((d) => d.id === wanted) ?? demos[0]!;
  let current = first.name;
  const shell = mountShell(document.getElementById("app")!, store, open);
  shell.setTitle(current);
  new FrameScheduler(store, () => !engine.exporting);
  installKeys(store);

  await open(first.name, first.html);
  try {
    const [effects, presets] = await Promise.all([engine.effects(), engine.presets()]);
    store.set({ effects, presets });
  } catch (e) {
    engineStatus("error");
    store.set({ status: "Engine unavailable", error: e instanceof Error ? e.message : String(e) });
    return;
  }
  store.set({ status: "Ready" });
  engineStatus("ready");
  await connectLive(store);
}

void boot();
