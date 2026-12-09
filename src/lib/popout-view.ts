/** True when this webview was opened as the active-camera pop-out. */
export function isPopoutView(search: string): boolean {
  const query = search.startsWith("?") ? search.slice(1) : search;
  return new URLSearchParams(query).get("view") === "popout";
}
