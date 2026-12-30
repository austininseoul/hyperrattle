import "./shell.css";
import { h } from "../core/dom";
import type { SoundPlayer } from "../core/sound";
import type { Store } from "../core/store";
import { mountDrawer } from "../drawer/index";
import { mountTimeline } from "../timeline/index";
import { mountViewport } from "../viewport/index";
import { acceptDrops, imagePicker, type OpenDocument } from "./files";
import { mountLibrary } from "./library";
import { notices } from "./notices";
import { mountSide } from "./side";
import { splitter } from "./splitter";
import { sequenceTabs } from "./tabs";

export function mountShell(root: HTMLElement, store: Store, player: SoundPlayer, open: OpenDocument): void {
  const app = h("div", { class: "shell" });
  const pickImage = imagePicker(store);
  const dock = (name: string, label: string, mount: (root: HTMLElement, store: Store) => void, ...extra: HTMLElement[]) => {
    const body = h("div", { class: "dock-body" });
    const el = h("section", { class: `dock dock-${name}`, "aria-label": label }, body, ...extra);
    return { el, mount: () => mount(body, store) };
  };

  const left = splitter(app, { label: "Resize library", name: "panel-w", axis: "x", direction: 1, initial: Math.min(411, innerWidth * 0.245), min: 250, max: () => innerWidth * 0.36 });
  const right = splitter(app, { label: "Resize properties", name: "inspect-w", axis: "x", direction: -1, initial: Math.min(416, innerWidth * 0.248), min: 290, max: () => innerWidth * 0.36 });
  const bottom = splitter(app, { label: "Resize timeline", name: "timeline-h", axis: "y", direction: -1, initial: Math.round(innerHeight * 0.504), min: 200, max: () => innerHeight * 0.74 });
  const side = splitter(app, { label: "Resize drawer", name: "drawer-w", axis: "x", direction: -1, initial: 380, min: 260, max: () => innerWidth * 0.5 });

  const docks = [
    dock("left", "Library", (body, s) => mountLibrary(body, s, player, pickImage), left),
    dock("center", "Composition", mountViewport),
    dock("right", "Inspector", mountSide, right),
    dock("timeline", "Timeline", mountTimeline),
    dock("drawer", "Drawer", mountDrawer, side),
  ];
  const [panel, viewport, inspector, timeline, drawer] = docks.map((d) => d.el);
  const row = h("div", { class: "bottom" }, bottom, sequenceTabs(store, open), timeline, drawer);
  app.append(h("main", { class: "workspace" }, panel!, viewport!, inspector!), row, notices(store));
  root.replaceChildren(app);
  acceptDrops(app, store, open);

  const syncDrawer = () => {
    row.classList.toggle("no-drawer", !store.s.drawerOpen);
    localStorage.setItem("hr.drawer", store.s.drawerOpen ? "open" : "closed");
  };
  store.on(["drawerOpen"], syncDrawer);
  syncDrawer();
  // Panels measure themselves on mount, so they mount into an attached, sized layout.
  for (const d of docks) d.mount();
}
