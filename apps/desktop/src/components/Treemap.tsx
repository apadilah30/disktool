import { useEffect, useMemo, useRef, useState } from 'react';
import type { MouseEvent } from 'react';
import type { ChildInfo } from '../api';
import { itemSize } from '../api';
import { formatBytes } from '../format';
import { squarify } from '../treemap';

interface Props {
  items: ChildInfo[];
  selectedId: number | null;
  onOpenDir: (item: ChildInfo) => void;
  onSelect: (item: ChildInfo) => void;
}

interface HoverState {
  item: ChildInfo;
  x: number;
  y: number;
}

interface Cell {
  item: ChildInfo;
  x: number;
  y: number;
  w: number;
  h: number;
}

function hueFor(name: string): number {
  let hash = 0;
  for (let i = 0; i < name.length; i += 1) hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  return hash % 360;
}

function colorFor(item: ChildInfo): string {
  const hue = hueFor(item.name);
  return item.kind === 'dir' ? `hsl(${hue} 46% 38%)` : `hsl(${hue} 22% 34%)`;
}

function truncate(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string {
  if (ctx.measureText(text).width <= maxWidth) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (ctx.measureText(`${text.slice(0, mid)}…`).width <= maxWidth) lo = mid;
    else hi = mid - 1;
  }
  return lo > 0 ? `${text.slice(0, lo)}…` : '…';
}

export function Treemap({ items, selectedId, onOpenDir, onSelect }: Props) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [hover, setHover] = useState<HoverState | null>(null);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const update = () => setSize({ w: el.clientWidth, h: el.clientHeight });
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const totalSize = useMemo(() => items.reduce((sum, item) => sum + itemSize(item), 0), [items]);

  const cells = useMemo<Cell[]>(() => {
    const visible = items.filter((item) => itemSize(item) > 0);
    if (visible.length === 0 || size.w < 8 || size.h < 8) return [];
    const sorted = [...visible].sort((a, b) => itemSize(b) - itemSize(a) || a.id - b.id);
    const rects = squarify(
      sorted.map((item) => itemSize(item)),
      0,
      0,
      size.w,
      size.h,
    );
    const out: Cell[] = [];
    rects.forEach((rect, index) => {
      if (rect.w >= 1.5 && rect.h >= 1.5) {
        out.push({ item: sorted[index], x: rect.x, y: rect.y, w: rect.w, h: rect.h });
      }
    });
    return out;
  }, [items, size.w, size.h]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.floor(size.w * dpr));
    canvas.height = Math.max(1, Math.floor(size.h * dpr));
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, size.w, size.h);

    const gap = 1;
    for (const cell of cells) {
      const w = Math.max(0, cell.w - gap);
      const h = Math.max(0, cell.h - gap);
      if (w <= 0 || h <= 0) continue;

      ctx.fillStyle = colorFor(cell.item);
      ctx.fillRect(cell.x, cell.y, w, h);

      if (hover?.item.id === cell.item.id) {
        ctx.fillStyle = 'rgba(255,255,255,0.14)';
        ctx.fillRect(cell.x, cell.y, w, h);
      }
      if (selectedId === cell.item.id) {
        ctx.strokeStyle = '#f8fafc';
        ctx.lineWidth = 2;
        ctx.strokeRect(cell.x + 1, cell.y + 1, Math.max(0, w - 2), Math.max(0, h - 2));
      }

      if (w > 58 && h > 18) {
        ctx.save();
        ctx.beginPath();
        ctx.rect(cell.x + 5, cell.y + 2, w - 10, h - 4);
        ctx.clip();
        ctx.fillStyle = 'rgba(255,255,255,0.94)';
        ctx.font = '600 12px "Segoe UI", system-ui, sans-serif';
        ctx.textBaseline = 'top';
        const label = cell.item.kind === 'dir' ? `${cell.item.name}` : cell.item.name;
        ctx.fillText(truncate(ctx, label, w - 12), cell.x + 6, cell.y + 6);
        if (h > 36) {
          ctx.fillStyle = 'rgba(255,255,255,0.72)';
          ctx.font = '11px "Segoe UI", system-ui, sans-serif';
          const pct = totalSize > 0 ? ((itemSize(cell.item) / totalSize) * 100).toFixed(1) : '0';
          ctx.fillText(truncate(ctx, `${formatBytes(itemSize(cell.item))} · ${pct}%`, w - 12), cell.x + 6, cell.y + 22);
        }
        ctx.restore();
      }
      if (selectedId === cell.item.id) {
        ctx.strokeStyle = '#f8fafc';
        ctx.lineWidth = 2;
        ctx.strokeRect(cell.x + 1, cell.y + 1, Math.max(0, w - 2), Math.max(0, h - 2));
      }
    }
  }, [cells, hover, selectedId, size.w, size.h, totalSize]);

  const findCell = (clientX: number, clientY: number): Cell | null => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    const px = clientX - rect.left;
    const py = clientY - rect.top;
    for (let i = cells.length - 1; i >= 0; i -= 1) {
      const c = cells[i];
      if (px >= c.x && px <= c.x + c.w && py >= c.y && py <= c.y + c.h) return c;
    }
    return null;
  };

  const handleMove = (event: MouseEvent<HTMLCanvasElement>) => {
    const cell = findCell(event.clientX, event.clientY);
    if (!cell) {
      setHover(null);
      return;
    }
    const wrap = wrapRef.current;
    if (!wrap) return;
    const wrapRect = wrap.getBoundingClientRect();
    setHover({
      item: cell.item,
      x: event.clientX - wrapRect.left,
      y: event.clientY - wrapRect.top,
    });
  };

  const handleClick = (event: MouseEvent<HTMLCanvasElement>) => {
    const cell = findCell(event.clientX, event.clientY);
    if (!cell) return;
    if (cell.item.kind === 'dir') onOpenDir(cell.item);
    else onSelect(cell.item);
  };

  return (
    <div className="treemap-wrap" ref={wrapRef}>
      <canvas
        ref={canvasRef}
        className="treemap-canvas"
        style={{ width: size.w, height: size.h, cursor: hover ? 'pointer' : 'default' }}
        onMouseMove={handleMove}
        onMouseLeave={() => setHover(null)}
        onClick={handleClick}
        role="img"
        aria-label="Peta ruang folder"
      />
      {cells.length === 0 && (
        <div className="treemap-empty">Tidak ada item berukuran lebih dari 0 B di folder ini.</div>
      )}
      {hover && (
        <div
          className="treemap-tip"
          style={{
            left: Math.min(hover.x + 14, Math.max(8, size.w - 280)),
            top: Math.min(hover.y + 16, Math.max(8, size.h - 92)),
          }}
        >
          <div className="tip-name">{hover.item.name}</div>
          <div className="tip-meta">
            {hover.item.kind === 'dir' ? 'Folder' : 'Berkas'} · {formatBytes(itemSize(hover.item))}
            {totalSize > 0 && ` · ${((itemSize(hover.item) / totalSize) * 100).toFixed(1)}% folder ini`}
          </div>
          {hover.item.recallOnAccess && <div className="tip-warn">Placeholder cloud — tidak diunduh</div>}
          {hover.item.error && <div className="tip-warn">Tidak dapat dibaca</div>}
          <div className="tip-hint">
            {hover.item.kind === 'dir' ? 'Klik untuk membuka folder' : 'Klik untuk memilih berkas'}
          </div>
        </div>
      )}
    </div>
  );
}
