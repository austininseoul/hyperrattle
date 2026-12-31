import "./styles/tokens.css";
import { missingMedia } from "./core/insert";
import { restoreMedia } from "./core/media";
import { SoundPlayer } from "./core/sound";
import { Store } from "./core/store";
import { demos } from "./demos/index";
import { createEngine } from "./engine/client";
import { FrameScheduler } from "./engine/frames";
import { mountShell } from "./shell/index";
import { installKeys } from "./shell/keys";
import { connectLive } from "./shell/live";
import { openSequence } from "./shell/tabs";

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

  await restoreMedia();
  const open = async (title: string, html: string) => {
    if (!(await openSequence(store, title, html))) return;
    const lost = store.s.doc ? missingMedia(store.s.doc) : [];
    if (lost.length) store.set({ error: `${lost.length} media ${lost.length === 1 ? "file is" : "files are"} not in this browser: ${lost.slice(0, 3).join(", ")}` });
  };
  const wanted = new URLSearchParams(location.search).get("demo");
  const first = demos.find((d) => d.id === wanted) ?? demos[0]!;
  const player = new SoundPlayer(store);
  mountShell(document.getElementById("app")!, store, player, open);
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
