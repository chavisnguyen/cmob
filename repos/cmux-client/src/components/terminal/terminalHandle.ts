/** Engine-neutral view of a mounted terminal, as needed by the viewport gesture code. */
export interface TerminalHandle {
  cols: number;
  focus(): void;
  scrollLines(lines: number): void;
  cellMetrics(): { cellWidth: number; cellHeight: number };
  /** Pixel size of the painted screen and of the scrollable host element (0 when unknown). */
  contentSize(): { screenWidth: number; scrollWidth: number; scrollHeight: number };
}

export const DEFAULT_CELL_WIDTH = 7.2;
export const DEFAULT_CELL_HEIGHT = 15.6;
