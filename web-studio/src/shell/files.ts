import { addImage } from "../core/actions";
import { h } from "../core/dom";
import { insertMedia } from "../core/insert";
import { importMedia, isMedia } from "../core/media";
import type { Store } from "../core/store";

export const BLANK_HTML = `<!doctype html>
<html>
<body>
<div id="composition" data-composition-id="untitled" data-width="1920" data-height="1080" data-duration="5" data-fps="30" style="background: #000000">
</div>
</body>
</html>
`;

const IMAGES = "image/png,image/jpeg,image/webp,image/gif,image/svg+xml";

export type OpenDocument = (title: string, html: string) => Promise<void>;

async function openFile(store: Store, file: File, open: OpenDocument): Promise<void> {
  if (IMAGES.split(",").includes(file.type)) return addImage(store, file);
  if (isMedia(file)) {
    try { return await insertMedia(store, await importMedia(file, store.s.folder)); } catch (e) { return store.set({ error: e instanceof Error ? e.message : String(e) }); }
  }
  if (!/\.html?$/i.test(file.name) && file.type !== "text/html") {
    store.set({ error: `${file.name} is not HTML, a picture, a video or a sound` });
    return;
  }
  try {
    await open(file.name, await file.text());
  } catch (e) {
    store.set({ error: `${file.name} could not be read: ${e instanceof Error ? e.message : String(e)}` });
  }
}

/** Returns an action that asks for one file. */
function picker(label: string, accept: string, use: (file: File) => void): () => void {
  const input = h("input", { type: "file", accept, hidden: true, "aria-label": label });
  input.addEventListener("change", () => {
    const file = input.files?.[0];
    input.value = "";
    if (file) use(file);
  });
  document.body.append(input);
  return () => input.click();
}
/** The action behind the Open button. */
export const filePicker = (store: Store, open: OpenDocument): (() => void) =>
  picker("Open HTML file", ".html,.htm,text/html", (file) => void openFile(store, file, open));
/** The action behind every "Image" button. */
export const imagePicker = (store: Store): (() => void) => picker("Add image", IMAGES, (file) => void addImage(store, file));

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
    const files = [...(e.dataTransfer?.files ?? [])];
    if (!files.length || e.defaultPrevented) return;
    e.preventDefault();
    void (async () => { for (const file of files) await openFile(store, file, open); })();
  });
}
