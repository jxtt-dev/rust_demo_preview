// Open a .dem, .rustpack, or .rustreplay with the File System Access picker. The `id` makes Chromium
// remember the last folder used, so the next open starts there. Browsers without
// the picker, and picker failures other than a cancel, use `fallback` instead
// (the hidden <input type="file">).

/** The part of `window` that the picker needs. TypeScript's DOM lib does not declare it. */
export interface FilePickerHost {
  showOpenFilePicker?: (options: {
    id: string;
    types: { description: string; accept: Record<string, string[]> }[];
  }) => Promise<{ getFile(): Promise<File> }[]>;
}

export async function pickReplayFile(
  fallback: () => void,
  host: FilePickerHost = window as FilePickerHost,
): Promise<File | null> {
  const picker = host.showOpenFilePicker;
  if (!picker) {
    fallback();
    return null;
  }
  try {
    const [handle] = await picker.call(host, {
      id: 'rustreplay',
      types: [{ description: 'Rust demo or replay', accept: { 'application/octet-stream': ['.rustpack', '.dem', '.rustreplay'] } }],
    });
    return handle ? await handle.getFile() : null;
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return null;
    fallback();
    return null;
  }
}
