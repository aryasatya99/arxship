/**
 * Where a context menu opens: at the pointer when it fits, otherwise
 * flipped up or left, and always inside the window (with a margin). A menu
 * taller than the window starts at the top margin and scrolls.
 */
export type MenuPlacement = { left: number; top: number; maxHeight: number | null };

const MARGIN = 8;

function axis(pointer: number, size: number, room: number): number {
  if (pointer + size <= room - MARGIN) return pointer;
  if (pointer - size >= MARGIN) return pointer - size;
  return Math.max(MARGIN, room - MARGIN - size);
}

export function menuPosition(
  pointer: { x: number; y: number },
  size: { width: number; height: number },
  viewport: { width: number; height: number },
): MenuPlacement {
  const tallest = Math.max(0, viewport.height - 2 * MARGIN);
  if (size.height > tallest) {
    return { left: Math.max(0, axis(pointer.x, size.width, viewport.width)), top: MARGIN, maxHeight: tallest };
  }
  return {
    left: Math.max(0, axis(pointer.x, size.width, viewport.width)),
    top: Math.max(0, axis(pointer.y, size.height, viewport.height)),
    maxHeight: null,
  };
}
