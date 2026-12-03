/** Previous and next follow the panel's row order across stories. */
export function rowNavigation<Row>(rows: readonly Row[], active: Row | undefined, pick: (row: Row) => void) {
  function move(step: -1 | 1) {
    // With no selection, next starts at the first row and previous at the last.
    const index = active === undefined ? (step === 1 ? -1 : 0) : rows.indexOf(active);
    pick(rows[(index + step + rows.length) % rows.length]);
  }

  return {
    previous: rows.length ? () => move(-1) : undefined,
    next: rows.length ? () => move(1) : undefined,
  };
}
