import "./shell.css";
import { h } from "../core/dom";
import type { Store } from "../core/store";
import { mountDrawer } from "../drawer/index";
import { mountPanel } from "../elements/index";
import { mountInspector } from "../inspector/index";
import { mountTimeline } from "../timeline/index";
import { mountViewport } from "../viewport/index";
import { imagePicker, type OpenDocument } from "./files";
import { iconRail } from "./iconrail";
import { notices } from "./notices";
import { splitter } from "./splitter";
import { titlebar } from "./titlebar";

export interface Shell { setTitle(title: string): void }

export function mountShell(root: HTMLElement, store: Store, open: OpenDocument): Shell {
  const app = h("div", { class: "shell" });
  const pickImage = imagePicker(store);
  const dock = (name: string, label: string, mount: (root: HTMLElement, store: Store) => void, ...extra: HTMLElement[]) => {
    const body = h("div", { class: "dock-body" });
    const el = h("section", { class: `dock dock-${name}`, "aria-label": label }, body, ...extra);
    return { el, mount: () => mount(body, store) };
  };

  const left = splitter(app, { label: "Resize create panel", name: "panel-w", axis: "x", direction: 1, initial: 272, min: 232, max: () => innerWidth * 0.28 });
  const right = splitter(app, { label: "Resize inspector", name: "inspect-w", axis: "x", direction: -1, initial: 288, min: 264, max: () => innerWidth * 0.32 });
  const bottom = splitter(app, { label: "Resize timeline", name: "timeline-h", axis: "y", direction: -1, initial: 281, min: 160, max: () => (innerHeight - 48) * 0.56 });
  const side = splitter(app, { label: "Resize drawer", name: "drawer-w", axis: "x", direction: -1, initial: 340, min: 260, max: () => innerWidth * 0.5 });

  const docks = [
    dock("left", "Create and effects", (body, s) => mountPanel(body, s, pickImage), left),
    dock("center", "Composition", mountViewport),
    dock("right", "Inspector", mountInspector, right),
    dock("timeline", "Timeline", mountTimeline),
    dock("drawer", "Drawer", mountDrawer, side),
  ];
  const [panel, viewport, inspector, timeline, drawer] = docks.map((d) => d.el);
  const row = h("div", { class: "bottom" }, bottom, timeline, drawer);
  const work = h("main", { class: "workspace" }, panel!, viewport!, inspector!);
  const bar = titlebar(app, store, open);
  app.append(bar.el, iconRail(store), work, row, notices(store));
  root.replaceChildren(app);

  const syncDrawer = () => {
    row.classList.toggle("no-drawer", !store.s.drawerOpen);
    localStorage.setItem("hr.drawer", store.s.drawerOpen ? "open" : "closed");
  };
  store.on(["drawerOpen"], syncDrawer);
  syncDrawer();
  // Always starts closed: the stage comes first, and the drawer is one click away.
  const syncPanel = () => work.classList.toggle("with-panel", store.s.railOpen);
  store.on(["railOpen"], syncPanel);
  syncPanel();
  // Panels measure themselves on mount, so they mount into an attached, sized layout.
  for (const d of docks) d.mount();
  return { setTitle: bar.setTitle };
}
