export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Squarified treemap layout (Bruls, Huizing, van Wijk). Values must be sorted descending;
 * the returned rectangles tile the input box exactly and keep cells close to square.
 */
export function squarify(values: number[], x: number, y: number, w: number, h: number): Rect[] {
  const total = values.reduce((sum, v) => sum + v, 0);
  if (total <= 0 || w <= 0 || h <= 0) return [];

  const areas = values.map((v) => (v / total) * w * h);
  const rects: Rect[] = [];
  let rx = x;
  let ry = y;
  let rw = w;
  let rh = h;
  let i = 0;

  while (i < areas.length) {
    if (rw <= 0.01 || rh <= 0.01) {
      // Floating-point remainder too thin to draw; pin leftovers into the last cell.
      for (let k = i; k < areas.length; k += 1) rects.push({ x: rx, y: ry, w: 0, h: 0 });
      break;
    }
    const shortSide = Math.min(rw, rh);
    const s2 = shortSide * shortSide;

    let rowSum = 0;
    let rowMax = 0;
    let rowMin = Infinity;
    let bestWorst = Infinity;
    let j = i;
    while (j < areas.length) {
      const a = areas[j];
      const nextSum = rowSum + a;
      const nextMax = Math.max(rowMax, a);
      const nextMin = Math.min(rowMin, a);
      const worst = Math.max((s2 * nextMax) / (nextSum * nextSum), (nextSum * nextSum) / (s2 * nextMin));
      if (j === i || worst <= bestWorst) {
        rowSum = nextSum;
        rowMax = nextMax;
        rowMin = nextMin;
        bestWorst = worst;
        j += 1;
      } else {
        break;
      }
    }

    if (rw >= rh) {
      // Lay the row out as a column along the left edge.
      const colW = rowSum / rh;
      let cy = ry;
      for (let k = i; k < j; k += 1) {
        const cellH = areas[k] / colW;
        rects.push({ x: rx, y: cy, w: colW, h: cellH });
        cy += cellH;
      }
      rx += colW;
      rw -= colW;
    } else {
      // Lay the row out along the top edge.
      const rowH = rowSum / rw;
      let cx = rx;
      for (let k = i; k < j; k += 1) {
        const cellW = areas[k] / rowH;
        rects.push({ x: cx, y: ry, w: cellW, h: rowH });
        cx += cellW;
      }
      ry += rowH;
      rh -= rowH;
    }
    i = j;
  }

  return rects;
}
