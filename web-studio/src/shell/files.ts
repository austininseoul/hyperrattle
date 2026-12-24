import { h } from "../core/dom";
import type { Store } from "../core/store";

export const BLANK_HTML = `<!doctype html>
<html>
<body>
<div id="composition" data-composition-id="untitled" data-width="1920" data-height="1080" data-duration="5" data-fps="30" style="background: #000000">
</div>
</body>
</html>
`;

export type OpenDocument = (title: string, html: string) => Promise<void>;

async function openFile(store: Store, file: File, open: OpenDocument): Promise<void> {
  if (!/\.html?$/i.test(file.name) && file.type !== "text/html") {
    store.set({ error: `${file.name} is not an HTML file` });
    return;
  }
  try {
    await open(file.name, await file.text());
  } catch (e) {
    store.set({ error: `${file.name} could not be read: ${e instanceof Error ? e.message : String(e)}` });
  }
}

/** Returns the action behind the Open button. */
export function filePicker(store: Store, open: OpenDocument): () => void {
  const input = h("input", { type: "file", accept: ".html,.htm,text/html", hidden: true, "aria-label": "Open HTML file" });
  input.addEventListener("change", () => {
    const file = input.files?.[0];
    input.value = "";
    if (file) void openFile(store, file, open);
  });
  document.body.append(input);
  return () => input.click();
}

export function acceptDrops(target: HTMLElement, store: Store, open: OpenDocument): void {
  const hasFile = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;
  addEventListener("dragover", (e) => {
    if (!hasFile(e) || e.defaultPrevented) return;
    e.preventDefault();
    target.classList.add("drop-target");
  });
  addEventListener("dragleave", (e) => { if (!e.relatedTarget) target.classList.remove("drop-target"); });
  addEventListener("drop", (e) => {
    target.classList.remove("drop-target");
    const file = e.dataTransfer?.files[0];
    if (!file || e.defaultPrevented) return;
    e.preventDefault();
    void openFile(store, file, open);
  });
}
