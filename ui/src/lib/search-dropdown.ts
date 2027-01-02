/** Position of the instrument search dropdown rendered in a portal above dock panels. */
export type SearchAnchor = {
  left: number;
  top: number;
  bottom: number;
  width: number;
  height: number;
};

export type SearchDropdownPosition = {
  left: number;
  top?: number;
  bottom?: number;
  width: number;
  maxHeight: number;
};

const MARGIN = 8;
const MAX_HEIGHT = 320;
const MIN_WIDTH = 280;

export function searchDropdownPosition(
  anchor: SearchAnchor,
  viewportWidth: number,
  viewportHeight: number,
): SearchDropdownPosition | null {
  // Hidden dock tab or a panel scrolled out of view.
  if (
    anchor.width === 0 ||
    anchor.height === 0 ||
    anchor.bottom < 0 ||
    anchor.top > viewportHeight ||
    anchor.left >= viewportWidth ||
    anchor.left + anchor.width <= 0
  ) {
    return null;
  }
  const width = Math.max(0, Math.min(Math.max(anchor.width, MIN_WIDTH), viewportWidth - MARGIN * 2));
  const left = Math.max(MARGIN, Math.min(anchor.left, viewportWidth - width - MARGIN));
  const below = viewportHeight - anchor.bottom - MARGIN;
  const above = anchor.top - MARGIN;
  if (below < 180 && above > below) {
    return {
      left,
      bottom: Math.max(MARGIN, viewportHeight - anchor.top),
      width,
      maxHeight: Math.max(0, Math.min(MAX_HEIGHT, above)),
    };
  }
  return {
    left,
    top: Math.max(MARGIN, anchor.bottom),
    width,
    maxHeight: Math.max(0, Math.min(MAX_HEIGHT, below)),
  };
}
