import { h } from "../core/dom";
import type { Store } from "../core/store";
import { mountActivity } from "./activity";
import { mountEditor } from "./editor";
import { mountFrameMd } from "./frame-md";
import "./drawer.css";

export function mountDrawer(root: HTMLElement, store: Store): void {
  const names = ["HTML", "frame.md", "Activity"];
  const tabs = names.map((name, i) => h("button", { class: "dw-tab", role: "tab", id: `dw-tab-${i}`, "aria-controls": `dw-pane-${i}` }, name));
  const panes = names.map((_, i) => h("section", { class: "dw-pane", role: "tabpanel", id: `dw-pane-${i}`, "aria-labelledby": `dw-tab-${i}` }));
  const list = h("div", { class: "dw-tabs", role: "tablist" }, ...tabs);
  root.append(h("div", { class: "dw" }, list, h("div", { class: "dw-body" }, ...panes)));
  const refreshEditor = mountEditor(panes[0]!, store);
  mountFrameMd(panes[1]!, store);
  mountActivity(panes[2]!, store);

  let active = 0;
  const select = (n: number) => {
    active = n;
    tabs.forEach((t, i) => {
      t.setAttribute("aria-selected", String(i === n));
      t.tabIndex = i === n ? 0 : -1;
      panes[i]!.classList.toggle("active", i === n);
    });
    if (n === 0) refreshEditor();
  };
  tabs.forEach((t, i) => t.addEventListener("click", () => select(i)));
  list.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    e.stopPropagation();
    select((active + (e.key === "ArrowRight" ? 1 : names.length - 1)) % names.length);
    tabs[active]!.focus();
  });
  select(0);
}
