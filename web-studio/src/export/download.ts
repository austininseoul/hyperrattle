/** Saves bytes or text through a temporary object URL. */
export function download(data: BlobPart | Blob, name: string, type = "application/octet-stream"): void {
  const url = URL.createObjectURL(data instanceof Blob ? data : new Blob([data], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  // Revoking synchronously can abort the download in some browsers.
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

export const fileStem = (id: string | undefined): string => (id ?? "").replace(/[^\w.-]+/g, "-") || "composition";
