/** Layouts stored in the window by older versions of Folio. */
const keys = {
  dock: 'folio.workspace.classic.v1',
  workspaces: 'folio.workspaces.v1',
};

type LegacyLayout = keyof typeof keys;

export function readLegacyLayout(layout: LegacyLayout): unknown {
  try {
    return JSON.parse(localStorage.getItem(keys[layout]) ?? 'null');
  } catch {
    return null;
  }
}

export function removeLegacyLayout(layout: LegacyLayout): void {
  localStorage.removeItem(keys[layout]);
}
